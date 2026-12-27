# 桌面程序 DTO 执行标准

**适用范围：** `desktop/` 的 Tauri 业务命令、请求、响应、进度事件、错误及其 TypeScript 调用方。新增接口按本文设计；修改已有接口时，核对受影响的契约和调用方。

**执行状态：** 本文遵守[桌面端架构规范](../技术方案/桌面端架构规范.md)。全部桌面业务命令已采用 `tauri-specta` 生成绑定，范围以[生成清单](../../desktop/src/api/generated/registry.json)的 `typed` 组为准。独立生成和检查入口已接入，见[工程用法](../../desktop/README.md)及[前后端契约检查](../技术方案/ENG-04-IPC契约选型验证.md)。生成绑定不能证明字段含义、顺序和副作用正确，仍须补充契约测试。使用新工程提交钩子时包含 IPC 检查，不得将前后端分别编译通过报告为契约已验证。

## 1. 核心原则

**Rust 定义对外契约，DTO 明确哪些业务事实可以跨边界传输，前端负责如何呈现。** DTO（Data Transfer Object，数据传输对象）是数据结构的职责，不是新的调用层，也不要求每个业务对象复制一份。

```text
Vue / ViewModel → src/api → Tauri Command → Service → Repository / 平台适配器
                       └─ IPC 契约 ─┘          ↑
                                      后台任务直接调用
```

接口的权威依据是 **Rust Command 签名、注册名称、公开类型和实际传输行为**。字段以 Serde 实际序列化、反序列化结果为准，参数名以 Tauri 实际接收的名称为准。程序从这些定义生成 TypeScript 类型和调用方法，不维护另一份独立的前端契约。业务含义、单位和副作用由 Service 契约及测试说明，不能从字段类型推断。

## 2. 各层职责与放置位置

以下路径相对于 `app/desktop/`。独立的 `social-dto` 仍受架构检查约束。

| 对象 | 位置 | 负责什么 | 不负责什么 |
| --- | --- | --- | --- |
| 存储记录、查询行 | `../social-dao/src/repositories/` | SQL、存储字段、记录映射 | 直接作为 IPC 返回类型、决定业务资格 |
| 业务 Model、Service 输入与结果 | `../social-model/src/models/` | 表达业务实体、值对象、操作及结果 | 依赖 Tauri、数据库连接或页面状态 |
| Service | `../social-service/src/services/` | 校验资格、计算指标、组合业务结果、决定状态和副作用 | 拼装页面文案、依赖 IPC 通道 |
| 专用 DTO 与纯转换 | `../social-dto/src/contracts/` 下按业务组织 | 显式选择输出字段，校验协议允许的数值和枚举，转换请求与结果 | 反调 Command、Service，依赖 Tauri、访问存储或平台、决定业务结果 |
| Command | `src-tauri/src/commands/` 下的命令入口 | 接收请求、调用 Service、映射错误、转接通道与进度 | 绕过 Service、执行存储操作或业务判断 |
| 类型化调用 | `src/api/` | 承载生成的绑定，必要时封装通道、二进制及错误适配 | 重写生成类型、跨步骤编排业务 |
| ViewModel、Vue | `src/` 对应功能模块 | 选择、展开、加载状态，日期、数字、颜色及文案展示 | 根据零散字段重新判定业务成败或采集资格 |

共享的纯数据类型可留在 `models/`，由 Command 直接使用。专用 DTO 转换采用显式构造、`From` 或 `TryFrom` 等纯转换；Service 不反向引用 `commands/`。后台任务使用普通 Rust 参数、结果和回调，不为了复用 DTO 而调用 Command。

## 3. 什么时候必须拆 DTO

| 情况 | 执行规则 |
| --- | --- |
| 内部对象含本地路径、原始载荷、凭据、内部控制字段，或同时用于持久化与对外输出且两者要求不同 | **必须分离**，按允许输出的字段构造响应。不能靠给内部模型不断增加 `#[serde(skip)]` 作为长期隔离手段 |
| 列表、详情或分析需要不同字段、不同粒度或不同权限范围 | 按业务用途定义不同结果，如 `ArticleListItem`、`ArticleDetail`。列表不传完整正文；不为每个 Vue 组件复制类型 |
| Service 结果已是稳定、最小、可公开的纯数据结构，字段、含义和传输形式完全一致 | **直接复用**。例如只读互动历史和手动同步可返回同一个 `MetricHistory`，不再逐字段复制 |
| 只有一个明确的标量参数，或操作没有返回数据 | 请求可直接使用 `id: String`；无数据的 JSON 响应在统一返回结构中使用 `data: null`，不另建空业务对象 |
| 区别只在日期格式、千分位、颜色、选中状态 | 由前端展示或 ViewModel 处理，不新增后端 DTO |

类型按业务意图命名，例如 `EditFollowRequest`、`BatchHistory`、`BatchEvent`。专用传输类型可用 `Dto` 后缀，**是否为 DTO 由用途决定，不由后缀决定**。不同模块同名类型导出到 TypeScript 时必须可区分，如 `batch::History` 与 `metrics::History`，不允许后者覆盖前者。

## 4. 先定义接口，再写实现

每个新增或变更的接口在对应业务技术方案或接口测试旁明确下列内容。同一规则引用已有业务规范，不另抄一套判断逻辑。

| 项目 | 必须说明 |
| --- | --- |
| 身份与调用 | 命令名、`generate_handler!` 注册、调用方、Service 入口、支持的平台及标识范围 |
| Request | 前端实际提交的参数名、嵌套层级、类型、单位、必填项、缺省值、`null` 及无效输入行为 |
| Response | 成功结果、字段含义、可空性、枚举值、集合顺序、空结果和不公开字段 |
| Event | 是否有进度通道，事件标签与载荷、顺序、结束条件、取消或断开行为；无事件则注明 |
| Error | 失败、取消、部分成功如何区分，前端可依赖的错误标识和允许展示的信息 |
| 副作用 | 是否只读、写入范围、重复调用、并发限制、失败回滚或恢复、是否允许自动重试 |

### 4.1 请求与注入参数

- 请求只接收完成操作需要的业务输入。Service 重新核验当前状态，不信任前端提交的资格、推算结果或内部文件路径。多平台对象使用显式平台或可唯一定位的内部 ID。
- `AppHandle`、`State`、`WebviewWindow` 等由 Tauri 注入，不生成前端业务参数。`Channel<T>` 由调用方建立并传入，不得误当成注入参数删除。
- 区分命令参数和对象内部字段。`fn sync_metrics(id: String)` 对应 `{ id }`；改为 `fn sync_metrics(request: SyncMetricsRequest)` 后，对应 `{ request: { id } }`。即使字段相同，增加包装层也是契约变更。

### 4.2 字段与序列化

| 规则 | 要求 |
| --- | --- |
| 命名 | 新命令沿用 `snake_case`；新结构化 JSON 字段默认 `camelCase`，Rust 字段使用 `snake_case` 并显式配置转换。存量 `missing_items` 等保持原名，不能借生成工具静默改名 |
| 可空与可省略 | `value: T \| null` 表示键存在、值可空；`value?: T` 表示键可缺失；两者均允许才写 `value?: T \| null`。分别验证请求和响应，不从 `Option<T>` 一律推导为可省略 |
| Serde | 核对 `rename`、`rename_all`、`flatten`、`tag`、`skip`、`skip_serializing_if`、`default` 及自定义转换。接收旧输入的默认值不意味着新响应会缺字段 |
| 状态与枚举 | 封闭的业务状态用 Rust 枚举表达，生成对应字面量联合。存量 `String` 不得仅在前端断言成有限枚举；先验证来源并约定未知值处理。未知状态不能默认展示为成功 |
| 标识与数值 | 原帖 ID 等不参与计算的外部标识用字符串。`i64`、`u64`、`usize` 映射为 JS `number` 前须证明并约束在安全整数范围内；超出范围使用字符串等无损表示，并做边界测试 |
| 时间与计量 | 时间点注明纪元、单位与时区；新接口默认 Unix 毫秒，前端按展示时区格式化。区分计划时间、实际观测时间和任务时间；区分缺失文章篇数与媒体项数 |
| 集合 | 明确顺序、长度及空集合含义。固定长度数组、元组不得降级为任意长度数组。未知不填零，近似数不伪装为精确值 |

### 4.3 统一 JSON 返回结构

Service 内部不依赖 IPC 返回结构；只判断是非且不会失败的函数直接返回 `bool`。Command 对外返回 `Result<ApiResponse<T>, ApiResponse<()>>`（可使用统一别名）。下列四个键始终存在：

| 字段 | 约定 |
| --- | --- |
| `code` | 整数。成功为 `200`，业务失败默认 `500`；自定义失败码不得为 `200` |
| `message` | 字符串，用于提示，不作为业务判断依据 |
| `data` | 成功时为命令声明的业务类型 `T`，无数据或失败时为 `null`。只有业务类型本身允许空值时，成功数据才可为空 |
| `extendData` | 扩展信息对象，无扩展信息时为 `null` |

例如判断结果为否时，成功通道返回 `{"code":200,"message":"操作成功","data":false,"extendData":null}`；无法完成判断时，拒绝通道可返回 `{"code":500,"message":"查询失败","data":null,"extendData":null}`。`src/api/` 统一处理业务返回，页面接收解包后的数据。不得用 `data` 的真假判断调用成败，也不得将拒绝转换为 `false`。原始字节响应及独立进度事件不套用此 JSON 结构。

### 4.4 事件、错误和二进制

- **进度事件：** `watch_batch` 等按实际标签和载荷生成可区分联合类型。例如 `Event::Review` 的 `type` 为 `review`，`Event::ScheduleError` 为 `scheduleerror`。验证各分支，不能只检查命令的最终响应。
- **错误：** `Result<T, E>` 的成功值与失败通道分开验证。JSON 命令的业务拒绝使用 §4.3 的结构；框架参数绑定失败、传输异常等不属于业务返回，不能假定其符合该结构。新接口需要按错误原因执行不同动作时，定义稳定错误码和安全消息；不得向前端返回凭据、原始堆栈等内部信息。取消、空结果和部分成功按各自契约处理，不能一律吞错返回空数组。
- **二进制：** 生成清单 `raw` 中的截图、图片、短文媒体及长文视频首帧命令在前端按 `ArrayBuffer` 接收，不按普通 JSON 或 `number[]` 生成。分别测试非空数据、约定的空数据和错误路径。

#### X 长文归档视频 IPC

`Reader → src/api/library → Command → archive Service → Library` 使用同一个视频块定位和校验入口。命令在 `src-tauri/src/main.rs` 同表注册，无进度事件。开始播放、首帧和外部播放接收 `{ id: string, versionId?: number | null, position: number }`：`id` 为归档 X 长文的帖子 ID，版本 ID 为正安全整数、仅限所属文章，省略或 `null` 查当前版；`position` 为从零开始的正文块位置（非负安全整数）。只接受未标记缺件且可读的本地视频块，文件非空且后缀与容器头匹配。视频播放不受同步参数或固定文件大小上限约束。不接收或返回文件路径，不写归档或数据库。

| 命令 | Service | 响应和副作用 |
| --- | --- | --- |
| `start_article_video` | `VideoPlayback::start` | 仅点击播放时请求。返回 `{ playbackId: string, url: string }`，供原生播放器读取该次打开的固定文件。每次重新校验并生成独立授权；标识和地址不持久化、不写日志。 |
| `stop_article_video` | `VideoPlayback::stop` | 接收 `{ playbackId: string }`，撤销标识并中断关联读取及阻塞连接。播放结束、主动关闭或卸载播放器时调用，普通暂停不调用。未知或已撤销的标识无操作。成功为 `data: null`。 |
| `get_article_video_poster` | `video_poster` | 进入视口才请求。Ubuntu 返回不超过 640×360 的 JPEG 首帧；无法生成或非适配平台返回空字节，不阻止播放。Ubuntu 上单个首帧解码限时 4 秒，串行执行。 |
| `open_article_video` | `open_video` | 仅显式点击；Ubuntu 重新校验可解码视频轨后尝试启动独立的 `ffplay`，成功响应 `data: null`。非适配平台拒绝。 |

`get_article({ id })`、`get_article_version({ id, versionId })` 及 `resync_article({ id })` 返回的 `article` 共用同一长文块契约：`missing` 为本地缺件原因（有键，非缺件为 `null`）；只有缺本地视频且有经 Service 校验的可用直链，才提供 `onlineVideoUrl`（字符串，否则不输出键）。只允许 HTTPS 的 `video.twimg.com` MP4/WebM，剥离查询参数，不回传未经校验的归档地址、本地路径或响应头。读取详情时不访问直链；用户点击后原生播放器直连，无播放 IPC、首帧、落盘归档或自动重试。没有直链或者直链失效时提供 `open_source({ id })`，沿用原帖校验和系统浏览器。三条详情路径入参、现有事件及其他副作用不变。

主窗口隐藏到托盘时，后端撤销播放授权，同时在保留的阅读页派发无载荷的 `window-hidden-to-tray` DOM 事件，供本地及在线播放器清理资源。参数绑定失败由 Tauri 返回；缺件、校验失败或播放服务不可用按 §4.3 业务拒绝，首帧的业务拒绝是安全提示字符串。不自动重试。既有短文及图片命令契约不变。

#### 发起采集 IPC

`CollectModal → src/api/collection → collect_content → collection::run`。命令在 `src-tauri/src/main.rs` 注册；定时任务绕过 IPC 调用同一个 Service。账号使用 X handle（不含 `@`）。

- `{ request: { mode: "authors", platform: "x", content: ["Articles", "post"], articleMinutes: 60, postMinutes: 15, author: null }, progress }`：`content` 必传，必须单选或双选，重复值不增加任务。`articleMinutes`、`postMinutes` 为按内容独立设置的回溯分钟数，缺省或 `null` 时各默认 60 分钟（1 小时），仅所选内容使用该值。传入值须为无符号 32 位整数，所选内容为 `0` 时走业务拒绝；两项都未选时拒绝提交。范围以本次任务开始时的 Unix 毫秒为终点，实际边界包含起止点，不受既有断点截断，也不推进定时断点。`author` 缺省或 `null` 为全体已启用作者，字符串为指定单个账号，字符串数组为手动指定名单。数组不能为空（业务拒绝）；按 X handle 不区分大小写去重，保留首次出现顺序。服务端复核指定名单资格，未通过的名单不创建对应类型的任务，不回退到全体。去重后只有一位时沿用单作者长文，指定多位时沿用长文批次。手动和长文历史重试不依赖定时开关、范围或时间。返回 `mode: "authors"`，`articles`、`posts` 均有键，未选为 `null`。长文分 `batch`（详细结果见批次历史）、`author`（带既有 `report` 及实际结束毫秒 `ended`）、`failed`（未完成任务调用，带 `message`）；短文分 `task`（带最终 `status`）和 `failed`（带 `message`）。一项失败不丢另一项结果。
- `{ request: { mode: "link", url: string }, progress }`：只接收原始链接，不接受调用者提供平台或内容类型。成功返回 `mode: "link"`、`content`、原帖字符串 `id`、`existing` 和有序 `warnings`（无警告为 `[]`）。短文已有时仍按原帖 ID 去重保存本次观测；两类单篇都不推进同步断点或计划时点。未知平台、无法确认目标类型、资格拒绝或归档失败走统一业务拒绝，不自动尝试另一类任务。
- `progress` 是必传通道。只有单作者长文使用 `{type:"author",progress}`（扫描、处理）和末尾 `{type:"authorFinished",ended}`（长文结束的 Unix 毫秒，与返回的 `ended` 相同，不含等待短文的时长）；`stop_author` 或断开作者进度时在下一检查点停止该长文任务。长文批次沿用 `watch_batch` 事件（`start.specified` 和 `batch_history.records[].specified` 标记手动指定的批次；旧记录、全体、定时和重试均为 `false`），短文通过同一订阅的 `postschanged` 通知读历史和作者明细。各类型互斥，混选不会因一方失败而短路；任务按原有逐作者事务保存，不自动重试整个 IPC 请求。
- `short_post_history(latestOnly)` 新增 `trigger`（`scheduled` / `manual`）及 `postId`（手动单链接的 X 帖子 ID，其余为 `null`）。短文 `from`、`to` 是请求窗边界，单链接两值等于发布时间；作者明细 `from` 给出各自实际下界；没有实际采集区间时为 `null`。定时窗口早于作者已有成功断点时，`coveredThrough` 是该断点毫秒值且显示为已覆盖，否则为 `null`。

#### X 短文素材库 IPC

`App → src/api/library → Command → short_post Service → ShortPost Repository`；两个命令在 `src-tauri/src/main.rs` 注册，无进度事件，不修改归档、同步进度或媒体存储。

| 命令 | 输入 | 输出 |
| --- | --- | --- |
| `list_short_posts` | 无业务参数 | `ApiResponse<ShortPostDto[]>`，每个已归档 X 原帖一条，发布时间（Unix 毫秒）倒序，同时间按帖子 ID 排序，无内容返回 `[]`。短文原文同时用于列表文本筛选和选中阅读，前端自行截行；引用按由外向内的顺序返回。互动项为十进制字符串或 `null`（未知），转发人按账号去重。只公开展示字段，不公开媒体 URL、原始载荷或采集账号 ID。归档读取/转换失败走统一业务拒绝。 |
| `get_short_post_media` | `{ id: string, depth: number, position: number, preview: boolean }`，`id` 是最外层归档原帖 ID；`depth`、`position` 是从零开始的引用深度和该帖媒体序号（无符号 32 位整数）；`preview` 为真时读取图片预览或视频封面，不读视频文件 | 非空原始媒体字节。`depth=0` 优先读取采集时已下载的本地媒体，图片预览可复用本地原图，视频仅显式点击时交给播放器。旧记录、缺失文件和引用媒体按需在线读取，不在阅读时落盘。在线来源只允许服务端按记录解析的 HTTPS X CDN，不跟随跳转，缩略图、图片和 MP4/WebM 视频分别限 2、16、32 MiB，单次请求限 20 秒，最多 4 个并发。缺项、不支持、请求失败或超限走字符串拒绝，不泄漏内部 URL。不自动重试。 |

## 5. 项目示例与判定

### 5.1 互动历史：复用同一响应，不混淆副作用

依据[互动数据更新技术方案](../技术方案/V0.2-互动数据更新.md)及 [Rust 互动模型](../../social-model/src/models/metrics.rs)：

| 命令 | 输入 | Service | 结果与副作用 |
| --- | --- | --- | --- |
| `metric_history` | `{ id: string }` | `metrics::history` | 只读；无观测时 `rows` 为空，`latest` 五项均为 `null` |
| `sync_metrics` | `{ id: string }` | `metrics::sync_one` | 复核资格并执行手动观测；独立成功操作追加快照，返回刷新后的历史。不能按只读查询自动重试 |

以下是**等价类型示意**，用于说明[生成结果](../../desktop/src/api/generated/commands.ts)保留的信息，不是要求前端再手写一份：

```ts
type Five<T> = [T, T, T, T, T]
type MetricHistory = {
  rows: { at: number; values: Five<string | null> }[]
  latest: Five<[string, number] | null>
}
```

五项顺序固定为**浏览、点赞、公开收藏、回复、转发**。`rows` 按实际观测时间倒序，只含当次观测值；`latest` 每项是最近有效值及其自身的观测毫秒时间。最近一次点赞未知、上一次为 `"0"` 时，最新行点赞为 `null`，`latest` 点赞保留 `"0"` 和上次时间。Service 决定取值，前端决定如何标注旧值。仅靠类型检查不能发现两个同类型指标调换顺序，必须用五项互不相同的样本验证。

### 5.2 任务历史：业务结果与显示文字分离

[任务模型](../../social-model/src/models/batch.rs)的 `Record.state` 使用 `RunState`；手动操作内部保留字符串，在[公开响应](../../social-dto/src/contracts/batch.rs)中校验为 `OperationKind` 和 `OperationOutcome`，未知值拒绝输出。`skipped` 表示跳过，不显示为成功。Service 分别给出作者统计 `authorCounts`、新文采集状态 `discoveryStatus` 和含互动复查的综合状态 `overallStatus`。前端只将结果映射为中文、颜色和筛选选项。不得靠 TypeScript 类型断言或兜底文案掩盖新增状态。

## 6. 生成、检查与变更流程

**以下命令覆盖全部已注册的业务接口。** 在 `desktop/` 下执行，生成与检查必须分开：

| 命令 | 目标行为 |
| --- | --- |
| `npm run generate:ipc` | 显式生成 TypeScript 类型、调用封装及接口清单，只写指定生成目录；相同输入和工具版本重复运行结果一致 |
| `npm run check:ipc` | 核对 Rust 定义、注册和调用名；核对自动生成的文件，运行接口测试；调用方的 TypeScript 类型及类型反例由 `npm run check:frontend` 检查，总入口 `npm run check` 分别调用这两项；在临时目录重建并比较，不修改源码、索引或日常数据。进度通道及截图、封面、媒体原始字节另有专项测试 |

1. **先确认工具边界。** 用真实接口验证 Serde、同名类型、整数、固定数组、事件、错误及二进制；工具不支持的契约提供显式适配和专项测试，不降级为 `any` 或静默略过。
2. **先改 Rust 契约与测试，再更新调用方。** 生成文件禁止手改。已迁移接口只能经 `src/api/` 的类型化入口调用，不另写一份 `invoke<T>`、同名手工类型或强制断言绕开检查。
3. **评审兼容性。** 参数改名、增删包装层、字段移除、枚举变化、可空性、单位和顺序变化均须评估影响。同步更新调用方和测试；涉及旧持久化格式时单独验证兼容性，不用 IPC 改名顺带改变存储格式。
4. **检查失败即停止放行。** 只要还有接口没有配置自动生成，`check:ipc` 就必须返回非零，即使接口名一致或没有前端调用。按接口列出后端定义、前端调用位置和修复建议。前后端定义不一致、自动生成的文件缺失或与后端定义不符、工具缺失、解析失败、未扫描到接口或必需测试未执行，也都必须返回非零。
5. **按注册清单检查。** 以当次扫描的命令全集为准，不写死接口数量。新增命令需要覆盖实际调用、序列化及错误处理；涉及进度和二进制响应的接口另测事件与字节边界。

## 7. 开发与评审验收清单

- [ ] 能指出调用方、Command、Service、数据来源及平台边界；说明复用或拆分 DTO 的理由。无数据库行、内部路径或敏感字段意外输出。
- [ ] 确认 JSON 命令的成功与业务拒绝均符合 §4.3，且重新生成后裸返回、错误类型退化或字段缺失仍会被拦截。验证 `false`、空值与失败互不混淆。
- [ ] 用真实 Rust 类型序列化响应和事件、反序列化请求；断言字段名、层级、枚举、缺键与 `null`、零值、边界及禁止输出的字段。涉及 Tauri 注入、参数绑定和原始字节的另测 IPC 边界，不能用 JSON 测试替代。
- [ ] 用固定样本验证正常、拒绝、空结果、重复调用与失败副作用。涉及持久化使用隔离库，不依赖日常数据、账号或真实平台。
- [ ] 检查器接入后，在临时副本分别注入漏注册、`id` 改为 `articleId`、返回字段改名、枚举变化、固定数组长度变化、`null` 变缺键和前端文件未随后端定义更新；每项须定位并阻断。合法通道和二进制接口应通过。
- [ ] 在 `desktop/` 执行现有 `npm run check:arch`、`npm test`、`npm run build` 及适用的专项测试。接入生成后验证连续生成无额外差异、检查模式不改源码。
- [ ] 记录变更范围、测试结果、未覆盖项和兼容处理。未接入、未执行、失败与通过分别记录；具体工程门禁遵循[桌面端确定性工程保障](../技术方案/桌面端确定性工程保障.md)。
