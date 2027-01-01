use axum::{
    body::{to_bytes, Body, Bytes},
    extract::{rejection::PathRejection, Path, Query, Request, State},
    http::{header, HeaderMap, Method, StatusCode, Uri},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures_util::stream;
use serde::{de::DeserializeOwned, Serialize};
use social_dto::contracts::{api as dto, ApiResponse};
use social_model::models::api::{QueryError, QueryResult};
use social_service::services::archive::{article_service, ArticleService};
use std::{io, path::PathBuf, sync::Arc};
use subtle::ConstantTimeEq;
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};

pub(super) type Data = Arc<PathBuf>;
const RESPONSE_CHUNK_BYTES: usize = 64 * 1024;
#[cfg(test)]
mod media_tests;
#[derive(Clone)]
pub(super) struct ApiState {
    pub(super) data: Data,
    streams: Arc<Semaphore>,
    pub(super) media: Arc<Semaphore>,
    pub(super) video_tools: Arc<Semaphore>,
    stop: Token,
}
type Token = watch::Receiver<Option<String>>;
const INVALID: QueryError = QueryError::Invalid("请求参数或格式无效");
pub(super) fn router(data: Data, token: Token) -> Router {
    let state = ApiState {
        data,
        streams: Arc::new(Semaphore::new(16)),
        media: Arc::new(Semaphore::new(4)),
        video_tools: Arc::new(Semaphore::new(1)),
        stop: token.clone(),
    };
    Router::new()
        .route("/api/v1/bilibili/videos", get(bilibili_videos))
        .route("/api/v1/bilibili/videos/{id}", get(bilibili_video))
        .route("/api/v1/authors", get(authors))
        .route("/api/v1/short-posts", get(short_posts))
        .route("/api/v1/short-posts/{id}", get(short_post))
        .route(
            "/api/v1/short-posts/{id}/images/{position}",
            get(short_post_image),
        )
        .route("/api/v1/comments", get(comments))
        .route("/api/v1/articles", get(articles))
        .route("/api/v1/articles/{id}", get(article))
        .route("/api/v1/articles/{id}/cover", get(article_cover))
        .route(
            "/api/v1/articles/{id}/images/{position}",
            get(article_image),
        )
        .route(
            "/api/v1/articles/{id}/videos/{position}",
            get(article_video),
        )
        .route("/api/v1/articles/batch", post(batch))
        .route("/api/v1/articles/{id}/metrics", get(metrics))
        .route("/api/v1/articles/metrics/batch", post(metrics_batch))
        .route("/mcp", post(super::mcp::handle))
        .fallback(|| async { failure(StatusCode::NOT_FOUND, "接口不存在") })
        .method_not_allowed_fallback(|| async {
            failure(StatusCode::METHOD_NOT_ALLOWED, "不支持该方法")
        })
        .layer(middleware::from_fn_with_state(token, authorize))
        .with_state(state)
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
        QueryError::MediaNotFound(s) => (StatusCode::NOT_FOUND, s),
        QueryError::Unavailable(s) => (StatusCode::SERVICE_UNAVAILABLE, s),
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
pub(super) fn held_bytes_body(bytes: Vec<u8>, permit: Option<OwnedSemaphorePermit>) -> Body {
    let bytes = Bytes::from(bytes);
    Body::from_stream(stream::unfold(
        (bytes, 0usize, permit),
        |(bytes, offset, permit)| async move {
            if offset >= bytes.len() {
                drop(permit);
                return None;
            }
            let end = (offset + RESPONSE_CHUNK_BYTES).min(bytes.len());
            let chunk = bytes.slice(offset..end);
            Some((Ok::<_, io::Error>(chunk), (bytes, end, permit)))
        },
    ))
}
async fn respond_image(
    media: Arc<Semaphore>,
    f: impl FnOnce() -> QueryResult<(&'static str, Vec<u8>)> + Send + 'static,
) -> Response {
    let Ok(permit) = media.try_acquire_owned() else {
        return failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "媒体读取并发已满，请稍后重试",
        );
    };
    // Move the permit into the blocking task so cancelling the request keeps the
    // permit held until the blocking read and its buffer actually finish.
    match tokio::task::spawn_blocking(move || (f(), permit))
        .await
        .map_err(|_| QueryError::Internal)
    {
        Ok((Ok((mime_type, bytes)), permit)) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, mime_type)
            .header(header::CONTENT_LENGTH, bytes.len())
            .header(header::CACHE_CONTROL, "no-store")
            .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
            .body(held_bytes_body(bytes, Some(permit)))
            .unwrap(),
        Ok((Err(e), _)) | Err(e) => {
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
async fn bilibili_videos(State(s): State<ApiState>, uri: Uri) -> Response {
    respond(move || super::bilibili::list(&s.data, query(&uri)?)).await
}
async fn bilibili_video(State(s): State<ApiState>, path: ArticlePath) -> Response {
    respond(move || super::bilibili::detail(&s.data, &path.map_err(|_| INVALID)?.0)).await
}

async fn short_posts(State(s): State<ApiState>, uri: Uri) -> Response {
    respond(move || super::short_post::list(&s.data, query(&uri)?)).await
}
async fn short_post(State(s): State<ApiState>, path: ArticlePath, uri: Uri) -> Response {
    respond(move || {
        query::<EmptyQuery>(&uri)?;
        super::short_post::detail(&s.data, &path.map_err(|_| INVALID)?.0)
    })
    .await
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyQuery {}
async fn short_post_image(State(s): State<ApiState>, path: ArticleMediaPath, uri: Uri) -> Response {
    respond_image(s.media, move || {
        query::<EmptyQuery>(&uri)?;
        let (id, position) = path.map_err(|_| INVALID)?.0;
        let position = position
            .parse::<i64>()
            .map_err(|_| QueryError::Invalid("图片位置无效"))?;
        super::short_post::image(&s.data, &id, position).map(|image| (image.mime_type, image.bytes))
    })
    .await
}
async fn comments(State(s): State<ApiState>, uri: Uri) -> Response {
    respond(move || super::comments::list(&s.data, query(&uri)?)).await
}
async fn authors(State(s): State<ApiState>, uri: Uri) -> Response {
    respond(move || article_service().authors(&s.data, query(&uri)?)).await
}
async fn articles(State(s): State<ApiState>, uri: Uri) -> Response {
    respond(move || article_service().query_articles(&s.data, query(&uri)?)).await
}
type ArticlePath = Result<Path<String>, PathRejection>;
type ArticleMediaPath = Result<Path<(String, String)>, PathRejection>;
async fn article(State(s): State<ApiState>, path: ArticlePath, uri: Uri) -> Response {
    respond(move || {
        content(
            s.data,
            dto::ArticleRequest {
                id: path.map_err(|_| INVALID)?.0,
                format: query::<dto::FormatQuery>(&uri)?.format,
            },
        )
    })
    .await
}
async fn article_cover(State(s): State<ApiState>, path: ArticlePath) -> Response {
    respond_image(s.media, move || {
        article_service()
            .article_cover(&s.data, &path.map_err(|_| INVALID)?.0)
            .map(|image| (image.mime_type, image.bytes))
    })
    .await
}
async fn article_image(State(s): State<ApiState>, path: ArticleMediaPath) -> Response {
    respond_image(s.media, move || {
        let (id, raw_position) = path.map_err(|_| INVALID)?.0;
        let position = raw_position
            .parse::<i64>()
            .map_err(|_| QueryError::Invalid("图片位置无效"))?;
        article_service()
            .article_image(&s.data, &id, position)
            .map(|image| (image.mime_type, image.bytes))
    })
    .await
}
async fn article_video(
    State(s): State<ApiState>,
    path: ArticleMediaPath,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let (id, position) = match path.map_err(|_| INVALID).and_then(|p| {
        let (id, raw_position) = p.0;
        let position = raw_position
            .parse::<i64>()
            .map_err(|_| QueryError::Invalid("视频位置无效"))?;
        Ok((id, position))
    }) {
        Ok(v) => v,
        Err(e) => {
            let (code, message) = error(e);
            return failure(code, message);
        }
    };
    let permit = if method == Method::HEAD {
        None
    } else {
        match s.streams.clone().try_acquire_owned() {
            Ok(permit) => Some(permit),
            Err(_) => {
                return failure(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "视频流并发已满，请稍后重试",
                );
            }
        }
    };
    let data = s.data.clone();
    let (video, permit) = match tokio::task::spawn_blocking(move || {
        (
            article_service().open_external_video(&data, &id, position),
            permit,
        )
    })
    .await
    .map_err(|_| QueryError::Internal)
    {
        Ok((Ok(video), permit)) => (video, permit),
        Ok((Err(e), _)) | Err(e) => {
            let (code, message) = error(e);
            return failure(code, message);
        }
    };
    let len = video.byte_len();
    let mut response = Response::builder()
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, video.mime())
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    let range = if method == Method::GET && !headers.contains_key(header::IF_RANGE) {
        crate::article_video::select_range(&headers, len)
    } else {
        Ok(None)
    };
    let (offset, count) = match range {
        Ok(Some((first, last))) => {
            response = response
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_RANGE, format!("bytes {first}-{last}/{len}"));
            (first, last - first + 1)
        }
        Ok(None) => (0, len),
        Err(()) => {
            return response
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{len}"))
                .header(header::CONTENT_LENGTH, 0)
                .body(Body::empty())
                .unwrap();
        }
    };
    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        let stop = s.stop.clone();
        Body::from_stream(stream::try_unfold(
            (video, offset, count, permit, stop),
            |(video, offset, remaining, permit, mut stop)| async move {
                if remaining == 0 {
                    return Ok(None);
                }
                if stop.borrow().is_none() {
                    return Err(io::Error::from(io::ErrorKind::ConnectionAborted));
                }
                let chunk = tokio::select! {
                    biased;
                    _ = stop.wait_for(Option::is_none) => {
                        return Err(io::Error::from(io::ErrorKind::ConnectionAborted));
                    }
                    chunk = video.read_chunk(offset, remaining) => chunk?,
                };
                let size = chunk.len() as u64;
                Ok::<_, io::Error>(Some((
                    Bytes::from(chunk),
                    (video, offset + size, remaining - size, permit, stop),
                )))
            },
        ))
    };
    response
        .header(header::CONTENT_LENGTH, count)
        .body(body)
        .unwrap()
}
async fn batch(State(s): State<ApiState>, body: Bytes) -> Response {
    respond(move || contents(s.data, serde_json::from_slice(&body).map_err(|_| INVALID)?)).await
}
async fn metrics(State(s): State<ApiState>, path: ArticlePath) -> Response {
    respond(move || article_service().latest_metrics(&s.data, &path.map_err(|_| INVALID)?.0)).await
}
async fn metrics_batch(State(s): State<ApiState>, body: Bytes) -> Response {
    respond(move || {
        metric_items(
            s.data,
            serde_json::from_slice::<dto::MetricsRequest>(&body)
                .map_err(|_| INVALID)?
                .ids,
        )
    })
    .await
}

pub(super) fn content(d: Data, r: dto::ArticleRequest) -> QueryResult<dto::ArticleContentDto> {
    Ok(dto::ArticleContentDto::new(
        article_service().article_content(&d, &r.id)?,
        r.format,
    ))
}
pub(super) fn contents(d: Data, r: dto::BatchRequest) -> QueryResult<dto::BatchDto> {
    let result = article_service().articles_batch(&d, r.ids, r.filter, r.limit)?;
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
        items: article_service().latest_metrics_batch(&d, &ids)?,
    })
}
