use axum::{
    extract::connect_info::Connected,
    serve::{IncomingStream, Listener},
};
use futures_util::future::BoxFuture;
use social_service::services::archive::video_playback::VideoCancellation;
use std::{
    io,
    net::SocketAddr,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    sync::watch,
};

pub(super) struct PlaybackListener(pub TcpListener);

#[derive(Clone)]
pub(super) struct PlaybackConnection(watch::Sender<Option<VideoCancellation>>);

impl PlaybackConnection {
    pub(super) fn bind(&self, cancellation: VideoCancellation) {
        self.0.send_replace(Some(cancellation));
    }
}

impl Connected<IncomingStream<'_, PlaybackListener>> for PlaybackConnection {
    fn connect_info(stream: IncomingStream<'_, PlaybackListener>) -> Self {
        stream.io().connection.clone()
    }
}

pub(super) struct PlaybackSocket {
    stream: TcpStream,
    connection: PlaybackConnection,
    cancellation: Option<BoxFuture<'static, ()>>,
}

impl Listener for PlaybackListener {
    type Io = PlaybackSocket;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        let (stream, addr) = Listener::accept(&mut self.0).await;
        let (signal, mut receiver) = watch::channel::<Option<VideoCancellation>>(None);
        let cancelled = Box::pin(async move {
            let cancellation = receiver
                .wait_for(Option::is_some)
                .await
                .ok()
                .and_then(|value| value.clone());
            if let Some(mut cancellation) = cancellation {
                cancellation.cancelled().await;
            }
        });
        (
            PlaybackSocket {
                stream,
                connection: PlaybackConnection(signal),
                cancellation: Some(cancelled),
            },
            addr,
        )
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.0.local_addr()
    }
}

impl PlaybackSocket {
    fn check_cancelled(&mut self, cx: &mut Context<'_>) -> io::Result<()> {
        // Hyper may stop polling the body when the peer's receive window fills.
        // Poll revocation at the socket so its waker also interrupts blocked I/O.
        if let Some(cancellation) = self.cancellation.as_mut() {
            if cancellation.as_mut().poll(cx).is_pending() {
                return Ok(());
            }
            self.cancellation = None;
            // Discard queued writes on drop instead of lingering behind a full receive window.
            let _ = self.stream.set_zero_linger();
        }
        Err(io::ErrorKind::ConnectionAborted.into())
    }
}

impl AsyncRead for PlaybackSocket {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.check_cancelled(cx)?;
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for PlaybackSocket {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.check_cancelled(cx)?;
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        self.check_cancelled(cx)?;
        Pin::new(&mut self.stream).poll_write_vectored(cx, bufs)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.check_cancelled(cx)?;
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
