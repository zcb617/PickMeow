use super::http::{self, Data};
use axum::{
    body::Bytes,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use social_dto::contracts::api::MetricToolRequest;
use social_model::models::api::{QueryError, QueryResult};
use social_service::services::archive;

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
    json!({"tools":[
    {"name":"list_authors","description":"查询作者及归档统计","inputSchema":schema(json!({"q":string,"onlyWithArticles":{"type":"boolean"}}))},
    {"name":"list_articles","description":"筛选文章元数据，互动条件基于最新快照","inputSchema":schema(list)},
    {"name":"get_article","description":"以文章 ID 获取最新正文","inputSchema":article},
    {"name":"get_articles_batch","description":"按 ids 或筛选条件取最多 20 篇正文，二选一","inputSchema":schema(batch)},
    {"name":"get_article_metrics","description":"按 id 或 ids 获取最新互动，二选一","inputSchema":schema(json!({"id":string,"ids":ids(100)}))}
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
fn invoke(data: Data, params: Value) -> QueryResult<Value> {
    let call: Call = decode(params)?;
    let mut args = call.arguments.unwrap_or_else(|| json!({}));
    Ok(match call.name.as_str() {
        "list_authors" => json!(archive::authors(&data, decode(args)?)?),
        "list_articles" => json!(archive::query_articles(&data, decode(args)?)?),
        "get_article" => json!(http::content(data, decode(args)?)?),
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
            json!(http::contents(data, decode(args)?)?)
        }
        "get_article_metrics" => {
            let r: MetricToolRequest = decode(args)?;
            match (r.id, r.ids) {
                (Some(id), None) => json!(archive::latest_metrics(&data, &id)?),
                (None, Some(ids)) => json!(http::metric_items(data, ids)?),
                _ => return Err(QueryError::Invalid("请提供 id 或 ids，二选一")),
            }
        }
        _ => return Err(QueryError::Invalid("未知工具")),
    })
}
fn rpc_error(id: Value, code: i32, message: &str) -> Response {
    Json(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})).into_response()
}
pub(super) async fn handle(State(data): State<Data>, body: Bytes) -> Response {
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
            let params = params.clone();
            let (is_error, text) = match tokio::task::spawn_blocking(move || invoke(data, params))
                .await
                .unwrap_or(Err(QueryError::Internal))
            {
                Ok(v) => (false, v.to_string()),
                Err(e) => (true, http::error(e).1.to_owned()),
            };
            json!({"isError":is_error,"content":[{"type":"text","text":text}]})
        }
        _ => return rpc_error(id.clone(), -32601, "未知方法"),
    };
    Json(json!({"jsonrpc":"2.0","id":id,"result":result})).into_response()
}
