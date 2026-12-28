# 对外数据接口与 MCP 服务

两个入口共用一个监听端口和[只读查询服务](../../social-service/src/services/archive/external.rs)，读取已归档的文章。查询不会启动采集、刷新互动、修改收藏或返回媒体文件路径。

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

[HTTP 入口](../../social-api/src/api/http.rs)限定请求体最多 256 KiB。JSON 接口成功返回 `code: 200`，结果在 `data` 中，另有 `message`、`extendData`；图片接口成功直接返回原始二进制、`Content-Type`（`image/jpeg`、`image/png`、`image/gif` 或 `image/webp`）、`Cache-Control: no-store` 与 `X-Content-Type-Options: nosniff`；视频接口支持 `HEAD` 与单区间 `Range`（`200` / `206` / `416`；不提供验证器，携带 `If-Range` 时按完整 `200` 返回），流式返回 `video/mp4` 或 `video/webm`。参数错误、未授权、资源不存在、方法不支持、查询失败与服务暂不可用（含媒体/视频并发满载）分别使用 HTTP 400、401、404、405、500、503。ID 以字符串传递，不转换成 JavaScript 数字。

| 请求 | 参数与返回值 |
| --- | --- |
| `GET /api/v1/authors` | `q` 搜索账号或昵称；`onlyWithArticles` 默认 true，设为 false 可包含尚无归档的关注账号。返回作者、关注状态、篇数和最近发布时间。 |
| `GET /api/v1/articles` | 按下表筛选。返回 `total`、`limit`、`offset`、`items`，列表不带完整正文。 |
| `GET /api/v1/articles/{id}` | 读取最新版本与图片、视频索引（`images`、`videos`）。`format=markdown` 为默认，改用 `format=json` 可取得有序内容块。 |
| `GET /api/v1/articles/{id}/cover` | 读取当前文章已归档的封面图二进制（并发上限 4 路，单张上限 32 MiB）。文章不存在、无封面或封面不可读返回 404；并发满载返回 503。 |
| `GET /api/v1/articles/{id}/images/{position}` | 读取当前文章正文指定 `position` 的本地归档图片二进制（并发上限 4 路，单张上限 32 MiB）。`position` 非法返回 400；文章不存在、该位置非图片或未归档返回 404；并发满载返回 503。 |
| `GET /api/v1/articles/{id}/videos/{position}` | 流式读取当前文章正文指定 `position` 的本地归档视频（支持 `HEAD` 与单区间 `Range`，并发上限 16 路，连接写空闲超时 30 秒自动释放，不设总时长截断）。`position` 非法返回 400；文章不存在、该位置非视频或未归档返回 404；流并发已满返回 503。 |
| `POST /api/v1/articles/batch` | JSON 传 `ids`（1～20 个，按首次出现去重）或 `filter`，二选一。仅筛选模式可在顶层传 `limit`（默认 10，最大 20），筛选对象内不能设置分页。支持 `format`。缺失项列入 `missingIds`。 |
| `GET /api/v1/articles/{id}/metrics` | 取最新互动。文章不存在返回 404；存在但没有快照时数据为 null。 |
| `POST /api/v1/articles/metrics/batch` | JSON 传 `ids`（1～100 个）。逐项通过 `found` 和 `metrics` 区分文章不存在与暂无观测。 |

### 列表筛选与排序

| 参数 | 含义 |
| --- | --- |
| `author` | 多个作者用逗号分隔，JSON 也支持数组。作者间取并集，账号忽略前导 @ 并按完整账号匹配，昵称按子串匹配。 |
| `from`、`to` | 按原文发布时间取闭区间。接受毫秒时间戳、带时区的时间或本地日期，日期起止分别取当天零点与 23:59:59.999。起点不能晚于终点。 |
| `q`、`title` | 全文检索与标题子串筛选，可以与结构化条件叠加。 |
| `state`、`favorite` | 正文状态为 `full`、`excerpt` 或 `unverified`。个人收藏是布尔值，与平台收藏数不同。 |
| `minViews`、`minLikes`、`minBookmarks`、`minReplies`、`minReposts` | 按最新互动快照设下限，未知值不能当成零，也不满足下限条件。 |
| `sort`、`order` | 支持 `published`、`views`、`likes`、`bookmarks`、`replies`、`reposts`；默认发布时间倒序，方向为 `asc` 或 `desc`。空值排末尾，同值再按发布时间和文章 ID 倒序。 |
| `limit`、`offset` | 单页 1～100 条，默认 20；偏移默认 0。 |

无论 `markdown` 还是 `json` 格式，正文结果均附带 `images` 与 `videos` 清单，列出封面图（`kind: "cover"`，存在时出现）、正文图片块（`kind: "block"`、`position`）及正文视频块（`position`）的本地可用状态 `available`（表示本地归档原文件存在且格式头有效，不保证视频一定可解码，也不包含本地文件路径）。Markdown 默认含标题、作者、发布时间、原文链接、状态与封面图状态（存在封面时），正文图片与视频分别标注 `[图片 position=N]` / `[视频 position=N]`（缺失时附 `（未归档）`）。JSON 以 `blocks` 返回 `position`、`kind`、`text` 及媒体块的 `available`。没有结构化块时回退到正文；摘录状态且正文为空时回退到摘录。字段定义见[请求与响应](../../social-dto/src/contracts/api.rs)、[查询模型](../../social-model/src/models/api.rs)及[查询实现](../../social-dao/src/repositories/archive/external.rs)。

## MCP 工具

[协议入口](../../social-api/src/api/mcp.rs) 为 `POST /mcp`，使用无状态 JSON-RPC 2.0。携带 `Origin` 的请求会被拒绝（403）。支持 `initialize`、`ping`、`tools/list`、`tools/call`；初始化时支持 `2025-03-26` 或 `2025-06-18`。通知不返回结果正文。调用工具应先检查 `result.isError`，成功时文本工具从 `result.content[0].text` 读取 JSON 文本，图片与视频抽帧工具同时返回元信息文本块与标准 `type: "image"` Base64 图像块。

- `list_authors` 和 `list_articles`：对应作者与文章列表。
- `get_article` 和 `get_articles_batch`：获取单篇或多篇正文与媒体索引，使用与 REST 相同的格式和数量限制。
- `get_article_metrics`：传 `id` 或 `ids`，二选一。
- `get_article_image`：传文章 `id`，并传 `cover: true` 或非负整数 `position`（二选一），按需读取本地归档的封面图或正文图片（单张上限 32 MiB，与 REST 图片共享 4 路并发上限）。
- `get_article_video_info`：传文章 `id` 与视频块非负整数 `position`，读取本地归档视频（首个非封面视频轨）的时长、分辨率、是否含音轨、MIME 与字节数（仅 Linux 支持且需安装 `ffprobe`，其他平台返回不可用错误；与抽帧共用单路视频处理额度，繁忙时快速返回 `isError`）。
- `get_article_video_frames`：传文章 `id` 与视频块非负整数 `position`，可选 `count`（默认 4、上限 8，按时长均匀抽帧；时长不大于 0.2 秒或未知时仅返回 1 帧）或 `timestamps`（1～8 个不超过视频时长的秒数，精看指定画面；临近结尾无帧时自动有限回退并在结果中返回实际定位秒数），两者不可同时传入；输出缩放到最大 `1280×720` 的 JPEG 图像序列（仅 Linux 支持且需安装 `ffmpeg` / `ffprobe`，同时占用单路视频处理额度与共享 4 路媒体并发许可，满载时快速返回 `isError`，并受总时限与断连取消约束）。

示例：请求可用工具列表。

```sh
curl -sS -H "Authorization: Bearer $API_TOKEN" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' "$base/mcp"
```

接入本机客户端参见[自动配置](对外数据接口-代理MCP与Skill自动配置.md)。回归测试见[接口测试](../../social-api/src/api/tests.rs)和[桌面端测试](../../desktop/tests/e2e/test_api_service.py)。
