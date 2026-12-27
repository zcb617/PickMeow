# X 短文获取：Service 与渠道接口

本文描述 X `Post` 的取数层。X 是内容平台，FxEmbed 是取数渠道。定时、任务历史、断点和媒体归档见 [X 短推采集与存储](X短推采集与存储方案.md)。

## 1. 范围

- 按作者采集其本人发布的短文和引用帖，不收回复、纯转发、其他作者的帖或 X `Articles` 长文。该筛选只作用于最外层帖子，不丢弃引用内容或互动计数。
- 一个请求只对应一个已关注且允许采集的 X 作者，按时间范围或条数取数。两种范围都不会改变关注名单、写入素材库或推进断点。
- 单链接识别与按作者列表是不同入口。它先验证目标帖子，再决定走长文还是短文的归档流程。

## 2. 调用关系

```text
按作者任务 → ShortPostService::collect
                     ├─ account::require_collectable（核验资格，取规范 handle）
                     └─ ShortPostSource::fetch（FxEmbed 请求、过滤、翻页、转换）
单链接任务 → collection::run → CollectionSource::lookup_link
```

`ShortPostSource` 不读业务数据库，不安排重试或更新任务进度；长文仍用独立的浏览器适配流程。[桌面端架构规范](桌面端架构规范.md)规定调用方、Service 和平台适配器的依赖方向。

## 3. 请求、模型与响应

| 类型 | 用途 |
| --- | --- |
| `FetchRequest { handle, scope }` | 规范 X handle；`FetchScope::TimeRange { from_ms, to_ms }` 为包含两端的 UTC 毫秒区间，`FetchScope::Count(n)` 为返回上限。调用方不传 URL、渠道名或游标。 |
| `ShortPost` | 字符串帖子 ID、原帖链接、作者、发布时间、正文、媒体、引用及回复/转发信息。按实际取得的数据填充，不用昵称替代账号，也不用观测时间替代发布时间。 |
| `FetchResult { posts, warning }` | 符合条件的帖子和可选的未完成提示。`warning` 表示有可用结果但不应将请求范围记为完整，无法返回可用结果的异常通过 `ImportResult` 返回。正常空结果与失败不同。 |

媒体取自 `media.all[]`，保留类型、地址、封面及可选尺寸、时长；正文来自 `text`。互动使用 `views`、`likes`、`bookmarks`、`replies`、`reposts`、`quotes`，实际的零保留，未知项不补零。引用来自 `quote` 对象，不从被引用次数 `quotes` 推断。

## 4. 组装与维护边界

渠道接口在 [X 短文平台模块](../../social-service/src/platforms/x/short_post/mod.rs)，以 `fetch(FetchRequest) -> Future<Output = ImportResult<FetchResult>>` 提供取数能力；业务规则在 [ShortPostService](../../social-service/src/services/short_post/mod.rs)，公共模型在 [short_post.rs](../../social-model/src/models/short_post.rs)。[组装层](../../social-service/src/services/short_post/assembly.rs)默认创建 FxEmbed 实例，把按作者取数注入 `ShortPostService`，同时封装单链接查找。列表渠道的替换点是 `ShortPostSource` 与组装层；单链接查找当前也在组装层调用 FxEmbed，并不属于 `ShortPostSource::fetch` 接口。调用方不应依赖具体渠道类型或分页字段。HTTPS 请求复用 [social-common HTTP 客户端](../../social-common/src/http.rs)。

## 5. FxEmbed 请求与分页

```text
GET https://api.fxtwitter.com/2/profile/{handle}/statuses?count=100&with_replies=0
User-Agent: social-workspace/0.1
```

1. 首屏和后续页都传 `count=100`、`with_replies=0`；读取响应 `results`，把非空 `cursor.bottom` 作为下一次请求的 `cursor` 参数。没有下一页标记（含空字符串）时结束。
2. 顶层 `author.screen_name` 必须与目标 handle 一致（忽略大小写），且无 `article`、`replying_to`、`reposted_by`。当前适配不绑定 X 数字用户 ID，不能仅凭 handle 校验识别账号转让。按帖子 ID 去重；按条数时以渠道返回顺序取够即停止，不足且已到末页则返回实际条数；`Count(0)` 不发起请求。
3. 时间来自 `created_timestamp`（Unix 秒）。入选帖及各层可见引用的时间都必须为正且可转为 JavaScript `Date` 范围内的毫秒；范围筛选只使用最外层原帖时间。
4. 单页请求限时 30 秒，且受同一作者整次取数 210 秒的预算约束。遇到请求失败、超时、整页响应无法解析或游标重复，有符合范围的结果时返回这些结果和警告，否则返回错误。

### 为什么按时间采集必须遍历至无游标

时间区间限制的是哪些原帖可用，不是从哪页停止。该接口未承诺页内和跨页按发布时间严格倒序；即使 `with_replies=0`，一条旧帖、或整页都早于下界，并不能证明后面没有范围内的帖子。接口的 `since` 不能替代区间筛选：它用于判断无翻页标记的请求中当前页是否有更新，有更新时仍返回正常列表，无法证明后续页的覆盖情况。因此手动与定时的按时间取数都逐页筛选，直至成功响应不再给出下一页标记。按条数仍可在取够时提前停止。

正常结束只说明渠道提供的分页已遍历，**不保证拿到了 X 的全部历史**。渠道若静默遗漏记录，客户端无法凭其响应还原；中断或转换警告也不能冒充正常结束。定时保留可用数据但不推进对应作者断点，手动任务始终不修改该断点。

### 可见性与转换错误

列表逐条解析，明确标记 `type: "tombstone"` 的顶层记录跳过、不占条数；引用中遇到该标记则从该层截断，保留外侧可见内容。其他结构异常或无效时间不是不可见标记：跳过受影响的整条帖子，继续处理余下记录和页面；返回的有效结果带警告，若没有有效结果则返回错误。整页结构错误按请求失败处理。

## 6. 单链接识别

`/2/status/{id}` 使用响应的 `status`：核对成功码、`type=status`、`provider=twitter`，并核对返回 ID、原帖 URL 里的 ID 和 handle、作者 handle；顶层纯转发不通过。目标不可见、无法确认类型或不匹配时拒绝，不改走另一种归档。通过后，顶层 `article` 标记指向长文归档，否则按短文处理。按作者列表的顶层回复过滤不用于单链接识别。

维护入口：[FxEmbed 实现](../../social-service/src/platforms/x/short_post/fxembed.rs) · [渠道分页和转换测试](../../social-service/src/platforms/x/short_post/fxembed/tests.rs) · [采集 IPC 契约](../技术规范/桌面程序DTO执行标准.md#发起采集-ipc)。
