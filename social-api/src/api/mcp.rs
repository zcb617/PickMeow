use super::http::{self, ApiState, Data};
use axum::{
    body::Bytes,
    extract::State,
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use social_dto::contracts::api::{
    ArticleImageMetaDto, ArticleVideoFrameMetaDto, ArticleVideoFramesMetaDto, ImageToolRequest,
    MetricToolRequest, VideoFramesToolRequest, VideoInfoToolRequest,
};
use social_dto::contracts::youtube::{
    YoutubeVideoDetailDto, YoutubeVideoDto, YoutubeVideoQuery, YoutubeVideoToolRequest,
};
use social_model::models::{
    api::{QueryError, QueryResult},
    youtube::ListQuery,
};
use social_service::services::{
    archive::{article_service, ArticleService},
    youtube,
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

struct CancelOnDrop(Arc<AtomicBool>);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum McpContent {
    Text {
        text: String,
    },
    Image {
        data: String,
        #[serde(rename = "mimeType")]
        mime_type: &'static str,
    },
}

#[derive(Serialize)]
struct ToolCallResult {
    #[serde(rename = "isError")]
    is_error: bool,
    content: Vec<McpContent>,
}

#[derive(Serialize)]
struct ToolCallEnvelope<'a> {
    jsonrpc: &'static str,
    id: &'a Value,
    result: ToolCallResult,
}

fn tools() -> Value {
    let string = json!({"type":"string"});
    let date = json!({"type":["integer","string"],"description":"发布时间：UTC 毫秒、ISO 8601 或本地日期"});
    let format = json!({"type":"string","enum":["markdown","json"]});
    let ids = |max: u32| json!({"type":"array","items":string,"minItems":1,"maxItems":max});
    let schema =
        |props: Value| json!({"type":"object","properties":props,"additionalProperties":false});
    let mut filters = json!({
        "author": {"oneOf":[string,{"type":"array","items":string}]},
        "from": date, "to": date, "title": string, "q": string,
        "state": {"type":"string","enum":["full","excerpt","unverified"]},
        "favorite": {"type":"boolean"},
        "sort": {"type":"string","enum":["published","views","likes","bookmarks","replies","reposts"]},
        "order": {"type":"string","enum":["asc","desc"]}
    });
    for field in [
        "minViews",
        "minLikes",
        "minBookmarks",
        "minReplies",
        "minReposts",
    ] {
        filters[field] = json!({"type":"integer"})
    }
    let mut list = filters.clone();
    list["offset"] = json!({"type":"integer","minimum":0});
    list["limit"] = json!({"type":"integer","minimum":1,"maximum":100});
    let mut batch = filters.clone();
    batch["filter"] = schema(filters);
    batch["ids"] = ids(20);
    batch["format"] = format.clone();
    batch["limit"] = json!({"type":"integer","minimum":1,"maximum":20});
    let mut article = schema(json!({"id":string,"format":format}));
    article["required"] = json!(["id"]);
    let mut image = schema(json!({
        "id": string,
        "cover": {"type":"boolean","description":"为 true 时读取文章封面图，不可与 position 同时为有效目标；传 position 时可省略或为 false"},
        "position": {"type":"integer","minimum":0,"description":"正文图片块的 position，与 cover: true 二选一"}
    }));
    image["required"] = json!(["id"]);
    let mut video_info = schema(json!({
        "id": string,
        "position": {"type":"integer","minimum":0,"description":"正文视频块的 position"}
    }));
    video_info["required"] = json!(["id", "position"]);
    let mut video_frames = schema(json!({
        "id": string,
        "position": {"type":"integer","minimum":0,"description":"正文视频块的 position"},
        "count": {"type":"integer","minimum":1,"maximum":8,"description":"概览模式均匀抽帧数量（默认 4，上限 8；不可与 timestamps 同时传入；两者均省略时默认 count=4）"},
        "timestamps": {"type":"array","items":{"type":"number","minimum":0},"minItems":1,"maxItems":8,"description":"精看模式指定秒数列表（1 至 8 个，不可与 count 同时传入，不可超出视频时长）"}
    }));
    video_frames["required"] = json!(["id", "position"]);
    let video_list = schema(json!({
        "keyword": string,
        "channelId": string,
        "fromDate": {"type":"string","format":"date","description":"发布日期下界（YYYY-MM-DD，含）"},
        "toDate": {"type":"string","format":"date","description":"发布日期上界（YYYY-MM-DD，含）"},
        "sort": {"type":"string","enum":["published","views","likes","comments"]},
        "offset": {"type":"integer","minimum":0},
        "limit": {"type":"integer","minimum":1,"description":"不指定时返回全部匹配项"}
    }));
    let mut youtube_video = schema(json!({"id":string}));
    youtube_video["required"] = json!(["id"]);
    let mut short_list = schema(json!({
        "author":{"oneOf":[string,{"type":"array","items":string}]},
        "includeReposts":{"type":"boolean","default":false}, "from":date,"to":date,"q":string,
        "hasQuote":{"type":"boolean"},"favorite":{"type":"boolean"},
        "sort":{"type":"string","enum":["published","views","likes","bookmarks","replies","reposts","quotes","collectedReplies"],"default":"published"},
        "order":{"type":"string","enum":["asc","desc"],"default":"desc"},
        "limit":{"type":"integer","minimum":1,"maximum":100,"default":20},"offset":{"type":"integer","minimum":0,"default":0}
    }));
    for name in [
        "minViews",
        "minLikes",
        "minBookmarks",
        "minReplies",
        "minReposts",
        "minQuotes",
    ] {
        short_list["properties"][name] = json!({"type":"integer","minimum":0});
    }
    let mut short_detail = schema(json!({"id":string}));
    short_detail["required"] = json!(["id"]);
    let mut short_image = schema(json!({"id":string,"position":{"type":"integer","minimum":0}}));
    short_image["required"] = json!(["id", "position"]);
    let mut comments = schema(json!({
        "id":string,"q":string,"author":{"oneOf":[string,{"type":"array","items":string}]},
        "authorOnly":{"type":"boolean","default":false},"directOnly":{"type":"boolean","default":false},
        "minLikes":{"type":"integer","minimum":0},"sort":{"type":"string","enum":["published","likes"],"default":"published"},
        "order":{"type":"string","enum":["asc","desc"],"description":"省略时 published 升序、likes 降序"},
        "limit":{"type":"integer","minimum":1,"maximum":100,"default":50},"offset":{"type":"integer","minimum":0,"default":0}
    }));
    comments["required"] = json!(["id"]);
    json!({"tools":[
    {"name":"list_short_posts","description":"筛选本地已归档 X 短文，默认按原作者匹配，includeReposts 可包含转推；正文最多 500 字符，不联网","inputSchema":short_list},
    {"name":"get_short_post","description":"读取本地 X 短文完整正文、引用链、媒体可用状态与评论采集摘要，不联网","inputSchema":short_detail},
    {"name":"get_short_post_image","description":"读取 X 短文外层指定 position 的本地归档图片，返回多模态图像，不联网、不回退下载","inputSchema":short_image},
    {"name":"list_comments","description":"分页筛选 X 长短文的本地已采评论，支持高赞排序、原作者与一级直回筛选，不联网","inputSchema":comments},
    {"name":"list_authors","description":"查询作者及归档统计","inputSchema":schema(json!({"q":string,"onlyWithArticles":{"type":"boolean"},"onlyWithContent":{"type":"boolean","description":"与 onlyWithArticles 互斥；true 包含有长文或短文的作者，false 包含无内容的关注账号"}}))},
    {"name":"list_articles","description":"筛选文章元数据，互动条件基于最新快照","inputSchema":schema(list)},
    {"name":"get_article","description":"以文章 ID 获取最新正文与图片、视频索引","inputSchema":article},
    {"name":"get_articles_batch","description":"按 ids 或筛选条件取最多 20 篇正文，二选一","inputSchema":schema(batch)},
    {"name":"get_article_metrics","description":"按 id 或 ids 获取最新互动，二选一","inputSchema":schema(json!({"id":string,"ids":ids(100)}))},
    {"name":"get_article_image","description":"按文章 ID 获取封面图或正文指定 position 的本地归档图片，返回多模态图像内容","inputSchema":image},
    {"name":"get_article_video_info","description":"按文章 ID 与视频块 position 获取本地归档视频的时长、分辨率、音轨与大小等元信息（仅 Linux 支持）","inputSchema":video_info},
    {"name":"get_article_video_frames","description":"按文章 ID 与视频块 position 均匀抽帧或按指定秒数抽取视频画面，返回多模态图像列表（仅 Linux 支持）","inputSchema":video_frames},
    {"name":"list_youtube_videos","description":"检索已归档的 YouTube 视频素材（标题、频道、逐字稿），仅返回元数据","inputSchema":video_list},
    {"name":"get_youtube_video","description":"按视频编号读取已归档的 YouTube 逐字稿全文及原有时间戳","inputSchema":youtube_video},
    {"name":"list_bilibili_videos","description":"检索本地已采集逐字稿的 B 站单视频与分集，仅返回元数据；排除未采占位，不联网或触发采集","inputSchema":video_list},
    {"name":"get_bilibili_video","description":"按 id（BV 号或 BV号_pN）读取已采集 B 站逐字稿全文、语言与原有时间戳；未采分集不可读取，不联网","inputSchema":youtube_video}
    ]})
}
#[derive(Deserialize)]
struct Call {
    name: String,
    arguments: Option<Value>,
}
fn decode<T: DeserializeOwned>(value: Value) -> QueryResult<T> {
    serde_json::from_value(value)
        .map_err(|_| QueryError::Invalid("工具参数无效，请检查字段名、类型和必填参数"))
}
fn text_content<T: Serialize>(value: T) -> QueryResult<Vec<McpContent>> {
    let text = serde_json::to_string(&value).map_err(|_| QueryError::Internal)?;
    Ok(vec![McpContent::Text { text }])
}
#[derive(Serialize)]
struct YoutubeVideoPage {
    limit: Option<u32>,
    offset: u32,
    items: Vec<YoutubeVideoDto>,
}

fn list_youtube_videos(
    data: &std::path::Path,
    query: YoutubeVideoQuery,
) -> QueryResult<YoutubeVideoPage> {
    let query = ListQuery::try_from(query).map_err(QueryError::Invalid)?;
    let videos = youtube::list(data, &query)
        .map_err(|_| QueryError::Unavailable("无法检索已归档的 YouTube 视频"))?;
    let items = videos
        .into_iter()
        .map(YoutubeVideoDto::try_from)
        .collect::<Result<_, _>>()
        .map_err(|_| QueryError::Internal)?;
    Ok(YoutubeVideoPage {
        limit: query.limit,
        offset: query.offset,
        items,
    })
}

fn invoke(data: Data, call: Call, cancel: &AtomicBool) -> QueryResult<Vec<McpContent>> {
    let mut args = call.arguments.unwrap_or_else(|| json!({}));
    match call.name.as_str() {
        "list_authors" => text_content(article_service().authors(&data, decode(args)?)?),
        "list_articles" => text_content(article_service().query_articles(&data, decode(args)?)?),
        "list_short_posts" => text_content(super::short_post::list(&data, decode(args)?)?),
        "get_short_post" => {
            let r: social_dto::contracts::api::ShortPostRequest = decode(args)?;
            text_content(super::short_post::detail(&data, &r.id)?)
        }
        "get_short_post_image" => {
            let r: social_dto::contracts::api::ShortPostImageRequest = decode(args)?;
            let image = super::short_post::image(&data, &r.id, r.position)?;
            let mut content = text_content(social_dto::contracts::api::ShortPostImageMetaDto {
                short_post_id: image.short_post_id,
                position: image.position,
                mime_type: image.mime_type,
                bytes: image.bytes.len(),
            })?;
            content.push(McpContent::Image {
                data: STANDARD.encode(image.bytes),
                mime_type: image.mime_type,
            });
            Ok(content)
        }
        "list_comments" => text_content(super::comments::list(&data, decode(args)?)?),
        "get_article" => text_content(http::content(data, decode(args)?)?),
        "list_youtube_videos" => {
            if args.get("favoritesOnly").is_some() {
                return Err(QueryError::Invalid(
                    "工具参数无效，请检查字段名、类型和必填参数",
                ));
            }
            text_content(list_youtube_videos(&data, decode(args)?)?)
        }
        "get_youtube_video" => {
            let r: YoutubeVideoToolRequest = decode(args)?;
            let detail = youtube::detail(&data, &r.id)
                .map_err(|_| QueryError::Unavailable("无法读取指定视频的已归档逐字稿"))?;
            text_content(YoutubeVideoDetailDto::try_from(detail).map_err(|_| QueryError::Internal)?)
        }
        "list_bilibili_videos" => text_content(super::bilibili::list(&data, decode(args)?)?),
        "get_bilibili_video" => {
            let r: social_dto::contracts::bilibili::BilibiliVideoToolRequest = decode(args)?;
            text_content(super::bilibili::detail(&data, &r.id)?)
        }
        "get_articles_batch" => {
            if args.get("ids").is_none() && args.get("filter").is_none() {
                let fields = args
                    .as_object_mut()
                    .ok_or(QueryError::Invalid("筛选条件必须为对象"))?;
                let format = fields.remove("format");
                let limit = fields.remove("limit");
                let filter = std::mem::take(fields);
                fields.insert("filter".into(), Value::Object(filter));
                if let Some(v) = format {
                    fields.insert("format".into(), v);
                }
                if let Some(v) = limit {
                    fields.insert("limit".into(), v);
                }
            }
            text_content(http::contents(data, decode(args)?)?)
        }
        "get_article_metrics" => {
            let r: MetricToolRequest = decode(args)?;
            match (r.id, r.ids) {
                (Some(id), None) => text_content(article_service().latest_metrics(&data, &id)?),
                (None, Some(ids)) => text_content(http::metric_items(data, ids)?),
                _ => Err(QueryError::Invalid("请提供 id 或 ids，二选一")),
            }
        }
        "get_article_image" => {
            let r: ImageToolRequest = decode(args)?;
            let image = match (r.cover, r.position) {
                (Some(true), None) => article_service().article_cover(&data, &r.id)?,
                (None | Some(false), Some(position)) => {
                    article_service().article_image(&data, &r.id, position)?
                }
                _ => {
                    return Err(QueryError::Invalid(
                        "请提供 cover: true 或非负整数 position，二选一",
                    ))
                }
            };
            let meta = ArticleImageMetaDto {
                article_id: image.article_id,
                kind: image.kind,
                position: image.position,
                mime_type: image.mime_type,
                bytes: image.bytes.len(),
            };
            let meta_text = serde_json::to_string(&meta).map_err(|_| QueryError::Internal)?;
            Ok(vec![
                McpContent::Text { text: meta_text },
                McpContent::Image {
                    data: STANDARD.encode(&image.bytes),
                    mime_type: image.mime_type,
                },
            ])
        }
        "get_article_video_info" => {
            let r: VideoInfoToolRequest = decode(args)?;
            text_content(article_service().article_video_info(&data, &r.id, r.position, cancel)?)
        }
        "get_article_video_frames" => {
            let r: VideoFramesToolRequest = decode(args)?;
            let result = article_service().article_video_frames(
                &data,
                &r.id,
                r.position,
                r.count,
                r.timestamps,
                cancel,
            )?;
            let frames_meta: Vec<_> = result
                .frames
                .iter()
                .enumerate()
                .map(|(index, frame)| ArticleVideoFrameMetaDto {
                    index,
                    timestamp_seconds: frame.timestamp_seconds,
                    mime_type: frame.mime_type,
                    bytes: frame.bytes.len(),
                })
                .collect();
            let meta = ArticleVideoFramesMetaDto {
                article_id: result.article_id,
                position: result.position,
                duration_seconds: result.duration_seconds,
                frame_count: frames_meta.len(),
                frames: frames_meta,
            };
            let meta_text = serde_json::to_string(&meta).map_err(|_| QueryError::Internal)?;
            let mut content = Vec::with_capacity(result.frames.len() + 1);
            content.push(McpContent::Text { text: meta_text });
            for frame in result.frames {
                content.push(McpContent::Image {
                    data: STANDARD.encode(&frame.bytes),
                    mime_type: frame.mime_type,
                });
            }
            Ok(content)
        }
        _ => Err(QueryError::Invalid("未知工具")),
    }
}
fn rpc_error(id: Value, code: i32, message: &str) -> Response {
    Json(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})).into_response()
}
fn tool_error_response(id: &Value, message: &str) -> Response {
    Json(json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {"isError": true, "content": [{"type": "text", "text": message}]}
    }))
    .into_response()
}
pub(super) async fn handle(State(state): State<ApiState>, body: Bytes) -> Response {
    let Ok(request) = serde_json::from_slice::<Value>(&body) else {
        return rpc_error(Value::Null, -32700, "JSON 解析失败");
    };
    if request["jsonrpc"] != "2.0" || !request["method"].is_string() {
        return rpc_error(Value::Null, -32600, "无效请求");
    }
    let Some(id) = request.get("id") else {
        // notifications/initialized and other notifications never require a session or reply.
        return StatusCode::ACCEPTED.into_response();
    };
    if !id.is_string() && !id.is_number() {
        return rpc_error(Value::Null, -32600, "无效请求 ID");
    }
    let params = &request["params"];
    let result = match request["method"].as_str().unwrap_or_default() {
        "initialize" => {
            let version = if params["protocolVersion"] == "2025-03-26" {
                "2025-03-26"
            } else {
                "2025-06-18"
            };
            json!({
                "protocolVersion":version,
                "capabilities":{"tools":{}},
                "serverInfo":{"name":"social-api","version":env!("CARGO_PKG_VERSION")}
            })
        }
        "ping" => json!({}),
        "tools/list" => tools(),
        "tools/call" => {
            let call: Call = match decode(params.clone()) {
                Ok(call) => call,
                Err(e) => return tool_error_response(id, http::error(e).1),
            };
            let media_permit = if matches!(
                call.name.as_str(),
                "get_article_image" | "get_article_video_frames" | "get_short_post_image"
            ) {
                match state.media.clone().try_acquire_owned() {
                    Ok(permit) => Some(permit),
                    Err(_) => return tool_error_response(id, "媒体读取并发已满，请稍后重试"),
                }
            } else {
                None
            };
            let video_permit = if matches!(
                call.name.as_str(),
                "get_article_video_info" | "get_article_video_frames"
            ) {
                match state.video_tools.clone().try_acquire_owned() {
                    Ok(permit) => Some(permit),
                    Err(_) => return tool_error_response(id, "视频处理繁忙，请稍后重试"),
                }
            } else {
                None
            };
            let cancel = Arc::new(AtomicBool::new(false));
            let _cancel_guard = CancelOnDrop(cancel.clone());
            let data = state.data;
            let rpc_id = id.clone();
            // Move permits into the blocking closure so cancelling the HTTP request
            // keeps them held until the blocking read/encoding finishes and drops buffers.
            let (serialized, media_permit) = tokio::task::spawn_blocking(move || {
                let _video_permit = video_permit;
                let (is_error, content) = match invoke(data, call, &cancel) {
                    Ok(content) => (false, content),
                    Err(e) => (
                        true,
                        vec![McpContent::Text {
                            text: http::error(e).1.to_owned(),
                        }],
                    ),
                };
                let envelope = ToolCallEnvelope {
                    jsonrpc: "2.0",
                    id: &rpc_id,
                    result: ToolCallResult { is_error, content },
                };
                let bytes = serde_json::to_vec(&envelope).unwrap_or_else(|_| {
                    "{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{\"code\":-32603,\"message\":\"响应编码失败\"}}"
                        .as_bytes()
                        .to_vec()
                });
                (bytes, media_permit)
            })
            .await
            .unwrap_or_else(|_| {
                let bytes = serde_json::to_vec(&ToolCallEnvelope {
                    jsonrpc: "2.0",
                    id,
                    result: ToolCallResult {
                        is_error: true,
                        content: vec![McpContent::Text {
                            text: "查询失败".into(),
                        }],
                    },
                })
                .unwrap_or_default();
                (bytes, None)
            });
            return Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::CONTENT_LENGTH, serialized.len())
                .body(http::held_bytes_body(serialized, media_permit))
                .unwrap();
        }
        _ => return rpc_error(id.clone(), -32601, "未知方法"),
    };
    Json(json!({"jsonrpc":"2.0","id":id,"result":result})).into_response()
}
