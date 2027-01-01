mod bilibili;
mod comments;
mod connection;
mod http;
mod mcp;
mod short_post;
#[cfg(test)]
mod tests;
use social_model::models::api::{ApiServiceConfig, ApiServiceRuntime};
use social_service::services::api_config;
use std::{path::PathBuf, sync::Arc};
use tokio::{
    net::TcpListener,
    sync::{watch, Mutex},
    task::JoinHandle,
    time::{timeout, Duration},
};

const DEFAULT_WRITE_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

type Snapshot = (ApiServiceConfig, ApiServiceRuntime);
pub struct ApiServerHandle {
    data: PathBuf,
    inner: Mutex<Server>,
}
struct Server {
    config: ApiServiceConfig,
    listener: Option<Listener>,
    error: Option<String>,
}
struct Listener {
    addr: String,
    token: watch::Sender<Option<String>>,
    task: JoinHandle<()>,
}
impl Listener {
    async fn bind(c: &ApiServiceConfig) -> Result<TcpListener, String> {
        TcpListener::bind((c.host.as_str(), c.port))
            .await
            .map_err(|e| {
                match e.kind() {
                    std::io::ErrorKind::AddrInUse => "监听端口已被占用，请更换端口",
                    _ => "无法绑定监听地址，请检查本机 IP 和端口权限",
                }
                .into()
            })
    }
    fn start(socket: TcpListener, data: PathBuf, c: &ApiServiceConfig) -> Self {
        Self::start_with_idle_timeout(socket, data, c, DEFAULT_WRITE_IDLE_TIMEOUT)
    }
    fn start_with_idle_timeout(
        socket: TcpListener,
        data: PathBuf,
        c: &ApiServiceConfig,
        write_idle_timeout: Duration,
    ) -> Self {
        let addr = socket.local_addr().expect("bound listener").to_string();
        let (token, mut stop) = watch::channel(Some(c.token.clone()));
        let router = http::router(Arc::new(data), stop.clone());
        let listener = connection::ApiListener::new(socket, stop.clone(), write_idle_timeout);
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = stop.wait_for(Option::is_none).await;
                })
                .await;
        });
        Self { addr, token, task }
    }
    async fn stop(mut self) {
        let _ = self.token.send(None);
        if timeout(Duration::from_secs(2), &mut self.task)
            .await
            .is_err()
        {
            self.task.abort();
        }
    }
}
impl Server {
    fn snapshot(&self) -> Snapshot {
        let runtime = match (&self.listener, &self.error) {
            (Some(l), _) if !l.task.is_finished() => ApiServiceRuntime::Running(l.addr.clone()),
            (_, Some(e)) => ApiServiceRuntime::Failed(e.clone()),
            _ if self.config.enabled => ApiServiceRuntime::Failed("接口服务已意外停止".into()),
            _ => ApiServiceRuntime::Stopped,
        };
        (self.config.clone(), runtime)
    }
    async fn stop(&mut self) {
        if let Some(listener) = self.listener.take() {
            listener.stop().await
        }
    }
    async fn restore(&mut self, data: PathBuf) {
        match Listener::bind(&self.config).await {
            Ok(socket) => self.listener = Some(Listener::start(socket, data, &self.config)),
            Err(e) => self.error = Some(e),
        }
    }
}
impl ApiServerHandle {
    pub async fn startup(data: PathBuf) -> Self {
        let mut server = Server {
            config: ApiServiceConfig::default(),
            listener: None,
            error: None,
        };
        match api_config::load(&data) {
            Err(e) => server.error = Some(e),
            Ok(config) => {
                server.config = config;
                if server.config.enabled {
                    match api_config::validate(server.config.clone()) {
                        Ok(valid) => {
                            server.config = valid;
                            server.restore(data.clone()).await
                        }
                        Err(e) => server.error = Some(e),
                    }
                }
            }
        }
        Self {
            data,
            inner: Mutex::new(server),
        }
    }
    pub async fn state(&self) -> Snapshot {
        self.inner.lock().await.snapshot()
    }
    pub async fn save(&self, config: ApiServiceConfig) -> Result<Snapshot, String> {
        let c = api_config::validate(config)?;
        let mut server = self.inner.lock().await;
        let live = server
            .listener
            .as_ref()
            .is_some_and(|l| !l.task.is_finished());
        let reuse =
            live && c.enabled && c.host == server.config.host && c.port == server.config.port;
        // Keep the old port live until commit unless it could overlap a wildcard binding.
        let released = live && !reuse && (!c.enabled || c.port == server.config.port);
        if released {
            server.stop().await
        }
        let change = async {
            let socket = if c.enabled && !reuse {
                Some(Listener::bind(&c).await?)
            } else {
                None
            };
            let data = self.data.clone();
            let next = c.clone();
            tokio::task::spawn_blocking(move || api_config::save(&data, next))
                .await
                .map_err(|_| "保存接口配置失败")??;
            Ok::<_, String>(socket)
        }
        .await;
        match change {
            Err(e) => {
                if released {
                    server.restore(self.data.clone()).await;
                }
                Err(e)
            }
            Ok(socket) => {
                if reuse {
                    if let Some(l) = &server.listener {
                        l.token.send_replace(Some(c.token.clone()));
                    }
                } else {
                    server.stop().await;
                    server.listener = socket.map(|s| Listener::start(s, self.data.clone(), &c));
                }
                server.config = c;
                server.error = None;
                Ok(server.snapshot())
            }
        }
    }
    pub async fn shutdown(&self) {
        self.inner.lock().await.stop().await
    }
}
