use axum::{
    body::{to_bytes, Body, Bytes},
    extract::{rejection::PathRejection, Path, Query, Request, State},
    http::{header, StatusCode, Uri},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::{de::DeserializeOwned, Serialize};
use social_dto::contracts::{api as dto, ApiResponse};
use social_model::models::api::{QueryError, QueryResult};
use social_service::services::archive;
use std::{path::PathBuf, sync::Arc};
use subtle::ConstantTimeEq;
use tokio::sync::watch;

pub(super) type Data = Arc<PathBuf>;
type Token = watch::Receiver<Option<String>>;
const INVALID: QueryError = QueryError::Invalid("请求参数或格式无效");
pub(super) fn router(data: Data, token: Token) -> Router {
    Router::new()
        .route("/api/v1/authors", get(authors))
        .route("/api/v1/articles", get(articles))
        .route("/api/v1/articles/{id}", get(article))
        .route("/api/v1/articles/batch", post(batch))
        .route("/api/v1/articles/{id}/metrics", get(metrics))
        .route("/api/v1/articles/metrics/batch", post(metrics_batch))
        .route("/mcp", post(super::mcp::handle))
        .fallback(|| async { failure(StatusCode::NOT_FOUND, "接口不存在") })
        .method_not_allowed_fallback(|| async {
            failure(StatusCode::METHOD_NOT_ALLOWED, "不支持该方法")
        })
        .layer(middleware::from_fn_with_state(token, authorize))
        .with_state(data)
}
fn failure(code: StatusCode, message: &str) -> Response {
    (code, Json(ApiResponse::error(code.as_u16(), message))).into_response()
}
async fn authorize(State(token): State<Token>, request: Request, next: Next) -> Response {
    let supplied = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.as_bytes().strip_prefix(b"Bearer "));
    let ok = token
        .borrow()
        .as_ref()
        .is_some_and(|expected| supplied.is_some_and(|s| bool::from(expected.as_bytes().ct_eq(s))));
    if !ok {
        return failure(StatusCode::UNAUTHORIZED, "未授权：访问令牌无效或缺失");
    }
    // No browser origins are trusted for the local MCP endpoint.
    if request.uri().path() == "/mcp" && request.headers().contains_key(header::ORIGIN) {
        return failure(StatusCode::FORBIDDEN, "不允许跨域访问");
    }
    let (parts, body) = request.into_parts();
    match to_bytes(body, 256 * 1024).await {
        Ok(b) => next.run(Request::from_parts(parts, Body::from(b))).await,
        Err(_) => failure(StatusCode::BAD_REQUEST, "请求体无效或超过 256 KiB"),
    }
}
pub(super) fn error(e: QueryError) -> (StatusCode, &'static str) {
    match e {
        QueryError::Invalid(s) => (StatusCode::BAD_REQUEST, s),
        QueryError::NotFound => (StatusCode::NOT_FOUND, "文章不存在"),
        QueryError::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "查询失败"),
    }
}
async fn respond<T: Serialize + Send + 'static>(
    f: impl FnOnce() -> QueryResult<T> + Send + 'static,
) -> Response {
    match tokio::task::spawn_blocking(f)
        .await
        .unwrap_or(Err(QueryError::Internal))
    {
        Ok(data) => Json(ApiResponse::success(data)).into_response(),
        Err(e) => {
            let (code, message) = error(e);
            failure(code, message)
        }
    }
}
fn query<T: DeserializeOwned>(uri: &Uri) -> QueryResult<T> {
    Query::<T>::try_from_uri(uri)
        .map(|q| q.0)
        .map_err(|_| INVALID)
}
async fn authors(State(d): State<Data>, uri: Uri) -> Response {
    respond(move || archive::authors(&d, query(&uri)?)).await
}
async fn articles(State(d): State<Data>, uri: Uri) -> Response {
    respond(move || archive::query_articles(&d, query(&uri)?)).await
}
type ArticlePath = Result<Path<String>, PathRejection>;
async fn article(State(d): State<Data>, path: ArticlePath, uri: Uri) -> Response {
    respond(move || {
        content(
            d,
            dto::ArticleRequest {
                id: path.map_err(|_| INVALID)?.0,
                format: query::<dto::FormatQuery>(&uri)?.format,
            },
        )
    })
    .await
}
async fn batch(State(d): State<Data>, body: Bytes) -> Response {
    respond(move || contents(d, serde_json::from_slice(&body).map_err(|_| INVALID)?)).await
}
async fn metrics(State(d): State<Data>, path: ArticlePath) -> Response {
    respond(move || archive::latest_metrics(&d, &path.map_err(|_| INVALID)?.0)).await
}
async fn metrics_batch(State(d): State<Data>, body: Bytes) -> Response {
    respond(move || {
        metric_items(
            d,
            serde_json::from_slice::<dto::MetricsRequest>(&body)
                .map_err(|_| INVALID)?
                .ids,
        )
    })
    .await
}

pub(super) fn content(d: Data, r: dto::ArticleRequest) -> QueryResult<dto::ArticleContentDto> {
    Ok(dto::ArticleContentDto::new(
        archive::article_content(&d, &r.id)?,
        r.format,
    ))
}
pub(super) fn contents(d: Data, r: dto::BatchRequest) -> QueryResult<dto::BatchDto> {
    let result = archive::articles_batch(&d, r.ids, r.filter, r.limit)?;
    Ok(dto::BatchDto {
        total: result.items.len(),
        items: result
            .items
            .into_iter()
            .map(|a| dto::ArticleContentDto::new(a, r.format))
            .collect(),
        missing_ids: result.missing_ids,
    })
}
pub(super) fn metric_items(d: Data, ids: Vec<String>) -> QueryResult<dto::MetricsDto> {
    Ok(dto::MetricsDto {
        items: archive::latest_metrics_batch(&d, &ids)?,
    })
}
