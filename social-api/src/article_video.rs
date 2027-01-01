//! Desktop-only, read-only playback transport. It never shares the public API listener.
mod connection;

use axum::{
    body::{Body, Bytes},
    extract::{ConnectInfo, Path, State},
    http::{header, HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use connection::{PlaybackConnection, PlaybackListener};
use futures_util::stream;
use social_service::services::archive::video_playback::VideoPlayback;
use social_service::services::archive::{article_service, ArticleService};
use std::{io, net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    net::TcpListener,
    sync::{watch, Mutex, Semaphore},
    task::JoinHandle,
};

pub struct ArticleVideoServer {
    state: PlaybackHttp,
    stop: watch::Sender<bool>,
    task: Mutex<Option<JoinHandle<io::Result<()>>>>,
}

#[derive(Clone)]
struct PlaybackHttp {
    address: SocketAddr,
    playback: Arc<VideoPlayback>,
    streams: Arc<Semaphore>,
}

impl ArticleVideoServer {
    pub async fn start() -> io::Result<Self> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
        let state = PlaybackHttp {
            address: listener.local_addr()?,
            playback: Default::default(),
            streams: Arc::new(Semaphore::new(32)),
        };
        let (stop, mut stopping) = watch::channel(false);
        let router = Router::new()
            .route("/article-video/{id}", get(serve))
            .with_state(state.clone());
        let playback = state.playback.clone();
        let task = tokio::spawn(async move {
            let serve = axum::serve(
                PlaybackListener(listener),
                router.into_make_service_with_connect_info::<PlaybackConnection>(),
            )
            .with_graceful_shutdown(async move {
                let _ = stopping.wait_for(|stop| *stop).await;
            });
            let expire = async move {
                let mut timer = tokio::time::interval(Duration::from_secs(60));
                loop {
                    timer.tick().await;
                    article_service().expire(&playback);
                }
            };
            tokio::select! { result = serve => result, () = expire => unreachable!() }
        });
        Ok(Self {
            state,
            stop,
            task: Mutex::new(Some(task)),
        })
    }

    pub fn playback(&self) -> &VideoPlayback {
        &self.state.playback
    }

    pub fn url(&self, id: &str) -> String {
        format!("http://{}/article-video/{id}", self.state.address)
    }

    pub async fn shutdown(&self) {
        article_service().stop_all(self.playback());
        self.stop.send_replace(true);
        if let Some(mut task) = self.task.lock().await.take() {
            if tokio::time::timeout(Duration::from_secs(2), &mut task)
                .await
                .is_err()
            {
                task.abort();
            }
        }
    }
}

async fn serve(
    State(state): State<PlaybackHttp>,
    ConnectInfo(connection): ConnectInfo<PlaybackConnection>,
    Path(id): Path<String>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    // Reject alternate Host values so a DNS rebind cannot give remote pages our origin.
    if headers
        .get(header::HOST)
        .is_none_or(|host| host != state.address.to_string().as_str())
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(video) = article_service().open(&state.playback, &id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let len = video.byte_len();
    let mut response = Response::builder()
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, video.mime())
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::REFERRER_POLICY, "no-referrer")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    // Range applies only to GET. There are no validators to satisfy If-Range.
    let range = if method == Method::GET && !headers.contains_key(header::IF_RANGE) {
        select_range(&headers, len)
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
        let Ok(permit) = state.streams.try_acquire_owned() else {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        };
        // A streaming GET owns its HTTP/1.1 connection through the final flush.
        // HEAD and rejection responses can still reuse connections.
        connection.bind(video.cancellation());
        response = response.header(header::CONNECTION, "close");
        Body::from_stream(stream::try_unfold(
            (video, offset, count, permit),
            |(mut video, offset, remaining, permit)| async move {
                if remaining == 0 {
                    return Ok(None);
                }
                let chunk = video.read_chunk(offset, remaining).await?;
                let size = chunk.len() as u64;
                Ok::<_, io::Error>(Some((
                    Bytes::from(chunk),
                    (video, offset + size, remaining - size, permit),
                )))
            },
        ))
    };
    response
        .header(header::CONTENT_LENGTH, count)
        .body(body)
        .unwrap()
}

// Only single byte ranges are needed for native playback. Ignore other units and
// multipart ranges rather than returning a misleading single part or building a multipart body.
pub(crate) fn select_range(headers: &HeaderMap, len: u64) -> Result<Option<(u64, u64)>, ()> {
    let mut values = headers.get_all(header::RANGE).iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(());
    }
    let (unit, spec) = value.to_str().map_err(|_| ())?.split_once('=').ok_or(())?;
    if !unit.eq_ignore_ascii_case("bytes") || spec.contains(',') {
        return Ok(None);
    }
    let (start, end) = spec.split_once('-').ok_or(())?;
    let number = |text: &str| -> Result<u64, ()> {
        if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
            return Err(());
        }
        Ok(text.bytes().fold(0u64, |n, b| {
            n.saturating_mul(10).saturating_add(u64::from(b - b'0'))
        }))
    };
    let last = len.checked_sub(1).ok_or(())?;
    if start.is_empty() {
        let suffix = number(end)?;
        return if suffix == 0 {
            Err(())
        } else {
            Ok(Some((len.saturating_sub(suffix), last)))
        };
    }
    let start = number(start)?;
    let end = if end.is_empty() {
        last
    } else {
        number(end)?.min(last)
    };
    if start > end {
        Err(())
    } else {
        Ok(Some((start, end)))
    }
}

#[cfg(test)]
mod tests;
