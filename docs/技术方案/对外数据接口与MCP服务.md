# 对外数据接口与 MCP 服务

两个入口共用一个监听端口和只读查询服务（[长文查询](../../social-service/src/services/archive/external.rs)、[短文查询](../../social-service/src/services/short_post/external.rs)、[评论查询](../../social-service/src/services/replies.rs)与[公共查询规则](../../social-service/src/services/query.rs)），读取本地已归档的 X 长文、X 短文、X 评论及视频逐字稿。查询以只读方式访问数据库，不会启动采集、刷新互动、修改收藏、触发在线媒体回退或返回本地文件路径。

## 启动与鉴权

在「接口服务」保存监听 IP、端口和令牌并启用。首次启动默认关闭，默认配置为 `0.0.0.0:18321`。只在本机使用时，改为 `127.0.0.1`。HTTP 不加密，不能把端口直接暴露到公网。令牌启用时为 16～256 个字符，不含空白。端口范围为 1024～65535。

所有请求携带 `Authorization: Bearer <token>`。以下示例假定已在当前终端设置环境变量 `API_TOKEN`。先查作者，再按收藏数取前五篇：

```sh
base=http://127.0.0.1:18321
curl -sS -H "Authorization: Bearer $API_TOKEN" "$base/api/v1/authors"
curl -sS -H "Authorization: Bearer $API_TOKEN" \
  "$base/api/v1/articles?state=full&sort=bookmarks&order=desc&limit=5"
```

[配置校验](../../social-service/src/services/api_config.rs)与[服务生命周期](../../social-api/src/api/mod.rs)分离。设置保存在 [api_service_config](../../social-dao/src/migrations/009_api_service_config.sql) 单行配置中，数据库和备份都须保护。监听地址不变时可原地更新令牌；更换端口时先尝试绑定，遇到同端口切换等必须先释放旧监听的情况，保存失败会尝试恢复旧服务。排查连接失败时同时检查保存的配置与实际运行状态。

## REST 路由

[HTTP 入口](../../social-api/src/api/http.rs)限定请求体最多 256 KiB。JSON 接口成功返回 `code: 200`，结果在 `data` 中，另有 `message`、`extendData`；图片接口成功直接返回原始二进制、`Content-Type`（`image/jpeg`、`image/png`、`image/gif` 或 `image/webp`）、`Cache-Control: no-store` 与 `X-Content-Type-Options: nosniff`；视频接口支持 `HEAD` 与单区间 `Range`（`200` / `206` / `416`；不提供验证器，携带 `If-Range` 时按完整 `200` 返回），流式返回 `video/mp4` 或 `video/webm`。参数错误、未授权、资源不存在、方法不支持、查询失败与服务暂不可用（含媒体/视频并发满载）分别使用 HTTP 400、401、404、405、500、503。ID 以字符串传递，不转换成 JavaScript 数字；短文、评论及视频接口的互动计数以十进制字符串或 `null` 返回（`null` 表示未知，不是 0）。

| 请求 | 参数与返回值 |
| --- | --- |
| `GET /api/v1/authors` | `q` 搜索账号或昵称；`onlyWithArticles` 默认 true，设为 false 可包含尚无归档的关注账号；新增互斥参数 `onlyWithContent`（`true` 包含有已归档长文或短文的作者，`false` 包含尚无归档内容的关注账号；不可与 `onlyWithArticles` 同传）。返回作者、关注状态、长文篇数、X 短文篇数（`shortPostCount`，仅按 X 原作者统计，非 X 平台为 0）和最近长文发布时间。 |
| `GET /api/v1/articles` | 按下表筛选。返回 `total`、`limit`、`offset`、`items`，列表不带完整正文。 |
| `GET /api/v1/articles/{id}` | 读取最新版本与图片、视频索引（`images`、`videos`）。`format=markdown` 为默认，改用 `format=json` 可取得有序内容块。 |
| `GET /api/v1/articles/{id}/cover` | 读取当前文章已归档的封面图二进制（并发上限 4 路，单张上限 32 MiB）。文章不存在、无封面或封面不可读返回 404；并发满载返回 503。 |
| `GET /api/v1/articles/{id}/images/{position}` | 读取当前文章正文指定 `position` 的本地归档图片二进制（并发上限 4 路，单张上限 32 MiB）。`position` 非法返回 400；文章不存在、该位置非图片或未归档返回 404；并发满载返回 503。 |
| `GET /api/v1/articles/{id}/videos/{position}` | 流式读取当前文章正文指定 `position` 的本地归档视频（支持 `HEAD` 与单区间 `Range`，并发上限 16 路，连接写空闲超时 30 秒自动释放，不设总时长截断）。`position` 非法返回 400；文章不存在、该位置非视频或未归档返回 404；流并发已满返回 503。 |
| `POST /api/v1/articles/batch` | JSON 传 `ids`（1～20 个，按首次出现去重）或 `filter`，二选一。仅筛选模式可在顶层传 `limit`（默认 10，最大 20），筛选对象内不能设置分页。支持 `format`。缺失项列入 `missingIds`。 |
| `GET /api/v1/articles/{id}/metrics` | 取最新互动。文章不存在返回 404；存在但没有快照时数据为 null。 |
| `POST /api/v1/articles/metrics/batch` | JSON 传 `ids`（1～100 个）。逐项通过 `found` 和 `metrics` 区分文章不存在与暂无观测。 |
| `GET /api/v1/short-posts` | 筛选已归档 X 短文列表，返回 `total`、`limit`、`offset`、`items`；正文超过 500 个 Unicode 字符时截断并标记 `textTruncated: true`，同时返回 `reposters`、`quoteAuthor`、`mediaCount`、6 项最新互动与本地已采评论数 `collectedRepliesCount`。 |
| `GET /api/v1/short-posts/{id}` | 按纯数字原帖 ID 读取单条短文完整正文、外到内展开的 `quotes` 引用链、`reposters`、外层媒体清单（含本地归档 `available`）、最新互动及观测时间 `metricsObservedMs`、评论采集摘要 `replies`。不存在返回 404。 |
| `GET /api/v1/short-posts/{id}/images/{position}` | 读取短文外层指定 `position` 的本地已归档图片二进制（与长文图片共享 4 路并发上限，单张上限 16 MiB，拒绝符号链接、格式不符且绝不在线回退）。短文或图片不可读返回 404；并发满载返回 503。 |
| `GET /api/v1/comments` | 必传纯数字原帖 `id`（X 长文与短文共用，同 ID 优先长文），分页筛选与排序已采集评论。返回 `rootType`、`rootAuthorHandle`、`scanStatus`（`not_collected` / `ok` / `failed`）、`finished`、`platformReplyCount`、`total` 与 `items`（含 `parentId`、`replyingTo`、`isRootAuthor` 与评论互动）。原帖不存在返回 404；尚未采集返回 200 空列表；上次失败但已落库部分分页评论时仍返回已存项。 |
| `GET /api/v1/bilibili/videos` | 按 `keyword`、`channelId`、`fromDate`、`toDate`、`sort`（`published`、`views`、`likes`、`comments`）、`offset`、`limit` 检索本地已采集逐字稿的 B 站单视频与分集，排除未采占位，仅返回元数据。 |
| `GET /api/v1/bilibili/videos/{id}` | 按列表返回的 `videoId`（`<BV>` 或 `<BV>_p<N>`）读取已采集 B 站逐字稿全文、语言与原有时间戳；未采分集不可读取。 |

### 长文列表筛选与排序

| 参数 | 含义 |
| --- | --- |
| `author` | 多个作者用逗号分隔，JSON 也支持数组。作者间取并集，账号忽略前导 @ 并按完整账号匹配，昵称按子串匹配。 |
| `from`、`to` | 按原文发布时间取闭区间。接受毫秒时间戳、带时区的时间或本地日期，日期起止分别取当天零点与 23:59:59.999。起点不能晚于终点。 |
| `q`、`title` | 全文检索与标题子串筛选，可以与结构化条件叠加。 |
| `state`、`favorite` | 正文状态为 `full`、`excerpt` 或 `unverified`。个人收藏是布尔值，与平台收藏数不同。 |
| `minViews`、`minLikes`、`minBookmarks`、`minReplies`、`minReposts` | 按最新互动快照设下限，未知值不能当成零，也不满足下限条件。 |
| `sort`、`order` | 支持 `published`、`views`、`likes`、`bookmarks`、`replies`、`reposts`；默认发布时间倒序，方向为 `asc` 或 `desc`。空值排末尾，同值再按发布时间和文章 ID 倒序。 |
| `limit`、`offset` | 单页 1～100 条，默认 20；偏移默认 0。 |

无论 `markdown` 还是 `json` 格式，长文正文结果均附带 `images` 与 `videos` 清单，列出封面图（`kind: "cover"`，存在时出现）、正文图片块（`kind: "block"`、`position`）及正文视频块（`position`）的本地可用状态 `available`（表示本地归档原文件存在且格式头有效，不保证视频一定可解码，也不包含本地文件路径）。Markdown 默认含标题、作者、发布时间、原文链接、状态与封面图状态（存在封面时），正文图片与视频分别标注 `[图片 position=N]` / `[视频 position=N]`（缺失时附 `（未归档）`）。JSON 以 `blocks` 返回 `position`、`kind`、`text` 及媒体块的 `available`。没有结构化块时回退到正文；摘录状态且正文为空时回退到摘录。

### 短文与评论筛选与排序

- **短文列表（`GET /api/v1/short-posts` / `list_short_posts`）**：
  - `author` 规则与长文一致，默认仅匹配原作者；传 `includeReposts: true` 时同时匹配转推人（`reposters`）。
  - `from`、`to` 与长文共用同一时间边界解析；`q` 忽略大小写匹配正文及任意层引用链正文；`hasQuote`、`favorite` 为可选布尔筛选。
  - 互动下限支持 `minViews`、`minLikes`、`minBookmarks`、`minReplies`、`minReposts`、`minQuotes`（均非负，未知值不满足下限，包括阈值 `0`）。
  - `sort` 支持 `published`（默认）、`views`、`likes`、`bookmarks`、`replies`、`reposts`、`quotes`、`collectedReplies`；`order` 默认 `desc`，可传 `asc`；空值恒排末尾，同值按发布时间和原帖 ID 倒序。`limit` 为 1～100（默认 20），`offset` 默认 0。
- **评论列表（`GET /api/v1/comments` / `list_comments`）**：
  - 必传 `id`；支持 `q`（评论正文子串）、`author`（评论者 handle 或昵称，多值并集）、`authorOnly`（仅原帖作者本人回复，与 `author` 取交集）、`directOnly`（仅直接回复原帖的一级评论）、`minLikes`（非负，未知值不满足）。
  - `sort` 支持 `published`（默认 `asc`）和 `likes`（默认 `desc`），显式 `order` 可覆盖；`likes` 未知排末尾；`limit` 为 1～100（默认 50），`offset` 默认 0。

字段定义见[请求与响应](../../social-dto/src/contracts/api.rs)、[查询模型](../../social-model/src/models/api.rs)、[X 只读模型](../../social-model/src/models/api/x.rs)、[长文查询实现](../../social-dao/src/repositories/archive/external.rs)、[短文查询实现](../../social-dao/src/repositories/short_post/external.rs)及[评论仓储](../../social-dao/src/repositories/replies.rs)。

## MCP 工具

[协议入口](../../social-api/src/api/mcp.rs) 为 `POST /mcp`，使用无状态 JSON-RPC 2.0。携带 `Origin` 的请求会被拒绝（403）。支持 `initialize`、`ping`、`tools/list`、`tools/call`；初始化时支持 `2025-03-26` 或 `2025-06-18`。通知不返回结果正文。调用工具应先检查 `result.isError`，成功时文本工具从 `result.content[0].text` 读取 JSON 文本，图片与视频抽帧工具同时返回元信息文本块与标准 `type: "image"` Base64 图像块。当前共注册 16 个只读工具：

- `list_authors` 和 `list_articles`：对应作者与长文列表；`list_authors` 支持 `onlyWithArticles` 或 `onlyWithContent`（互斥）并返回 `shortPostCount`。
- `get_article` 和 `get_articles_batch`：获取单篇或多篇长文正文与媒体索引，使用与 REST 相同的格式和数量限制。
- `get_article_metrics`：传 `id` 或 `ids`，二选一。
- `get_article_image`：传文章 `id`，并传 `cover: true` 或非负整数 `position`（二选一），按需读取本地归档的封面图或正文图片（单张上限 32 MiB，与 REST 图片共享 4 路并发上限）。
- `get_article_video_info`：传文章 `id` 与视频块非负整数 `position`，读取本地归档视频（首个非封面视频轨）的时长、分辨率、是否含音轨、MIME 与字节数（仅 Linux 支持且需安装 `ffprobe`，其他平台返回不可用错误；与抽帧共用单路视频处理额度，繁忙时快速返回 `isError`）。
- `get_article_video_frames`：传文章 `id` 与视频块非负整数 `position`，可选 `count`（默认 4、上限 8，按时长均匀抽帧；时长不大于 0.2 秒或未知时仅返回 1 帧）或 `timestamps`（1～8 个不超过视频时长的秒数，精看指定画面；临近结尾无帧时自动有限回退并在结果中返回实际定位秒数），两者不可同时传入；输出缩放到最大 `1280×720` 的 JPEG 图像序列（仅 Linux 支持且需安装 `ffmpeg` / `ffprobe`，同时占用单路视频处理额度与共享 4 路媒体并发许可，满载时快速返回 `isError`，并受总时限与断连取消约束）。
- `list_short_posts`：筛选本地已归档 X 短文元数据与预览正文，与 `GET /api/v1/short-posts` 共享参数、排序、截断与返回结构。
- `get_short_post`：按纯数字原帖 `id` 获取单条短文完整正文、引用链、外层媒体清单、最新互动观测时间与评论采集摘要。
- `get_short_post_image`：传短文 `id` 与外层图片非负整数 `position`，按需读取本地归档原图，返回元信息文本块与 Base64 图像块（单张上限 16 MiB，与长文图片/视频抽帧共享 4 路并发上限，绝不联网回退）。
- `list_comments`：按原帖纯数字 `id` 分页筛选与排序已采集的 X 长文或短文评论，与 `GET /api/v1/comments` 共享参数与返回结构。
- `list_youtube_videos` 和 `get_youtube_video`：按关键词、频道与发布日期检索本地已归档 YouTube 视频元数据，并按 `id` 读取逐字稿全文及已有时间戳。
- `list_bilibili_videos` 和 `get_bilibili_video`：按关键词、UP 主 UID 与自然日检索本地已采集逐字稿的 B 站单视频与分集（排除未采占位），并按 `videoId` 读取逐字稿全文、语言与原有时间戳。

示例：请求可用工具列表。

```sh
curl -sS -H "Authorization: Bearer $API_TOKEN" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' "$base/mcp"
```

接入本机客户端参见[自动配置](对外数据接口-代理MCP与Skill自动配置.md)。回归测试见[接口测试](../../social-api/src/api/tests.rs)、[X 短文与评论只读测试](../../social-api/src/api/tests/x_read.rs)和[桌面端测试](../../desktop/tests/e2e/test_api_service.py)。
