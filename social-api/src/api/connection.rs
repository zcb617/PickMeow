use axum::serve::Listener;
use futures_util::future::BoxFuture;
use std::{
    future::Future,
    io,
    net::SocketAddr,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    sync::watch,
    time::Sleep,
};

pub(super) struct ApiListener {
    listener: TcpListener,
    stop: watch::Receiver<Option<String>>,
    write_idle_timeout: Duration,
}

impl ApiListener {
    pub(super) fn new(
        listener: TcpListener,
        stop: watch::Receiver<Option<String>>,
        write_idle_timeout: Duration,
    ) -> Self {
        Self {
            listener,
            stop,
            write_idle_timeout,
        }
    }
}

pub(super) struct ApiSocket {
    stream: TcpStream,
    stop: Option<BoxFuture<'static, ()>>,
    write_idle: Option<Pin<Box<Sleep>>>,
    write_idle_timeout: Duration,
}

impl Listener for ApiListener {
    type Io = ApiSocket;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        let (stream, addr) = Listener::accept(&mut self.listener).await;
        let mut stop = self.stop.clone();
        let stopped = Box::pin(async move {
            let _ = stop.wait_for(Option::is_none).await;
        });
        (
            ApiSocket {
                stream,
                stop: Some(stopped),
                write_idle: None,
                write_idle_timeout: self.write_idle_timeout,
            },
            addr,
        )
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.listener.local_addr()
    }
}

impl ApiSocket {
    fn check_stop(&mut self, cx: &mut Context<'_>) -> io::Result<()> {
        if let Some(stop) = self.stop.as_mut() {
            if stop.as_mut().poll(cx).is_pending() {
                return Ok(());
            }
            self.stop = None;
            let _ = self.stream.set_zero_linger();
        }
        Err(io::ErrorKind::ConnectionAborted.into())
    }

    fn poll_write_idle<T>(
        &mut self,
        cx: &mut Context<'_>,
        result: Poll<io::Result<T>>,
    ) -> Poll<io::Result<T>> {
        match result {
            Poll::Ready(res) => {
                self.write_idle = None;
                Poll::Ready(res)
            }
            Poll::Pending => {
                let timer = self
                    .write_idle
                    .get_or_insert_with(|| Box::pin(tokio::time::sleep(self.write_idle_timeout)));
                if timer.as_mut().poll(cx).is_ready() {
                    self.write_idle = None;
                    let _ = self.stream.set_zero_linger();
                    return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
                }
                Poll::Pending
            }
        }
    }
}

impl AsyncRead for ApiSocket {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.check_stop(cx)?;
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for ApiSocket {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.check_stop(cx)?;
        let res = Pin::new(&mut self.stream).poll_write(cx, buf);
        self.poll_write_idle(cx, res)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        self.check_stop(cx)?;
        let res = Pin::new(&mut self.stream).poll_write_vectored(cx, bufs);
        self.poll_write_idle(cx, res)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.check_stop(cx)?;
        let res = Pin::new(&mut self.stream).poll_flush(cx);
        self.poll_write_idle(cx, res)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
