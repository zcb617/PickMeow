//! Chrome's user-approved remote debugging mode may not publish /json/version.
//! Only use the port file for the local browser, never for a Docker endpoint.
use futures_util::{SinkExt, StreamExt};
use std::{fs, net::SocketAddr, path::Path};
use tokio::net::TcpStream;
use tokio_tungstenite::{
    client_async_with_config,
    tungstenite::{protocol::WebSocketConfig, Message},
};

use super::{INVALID_RESPONSE, LIMIT};

pub(super) fn session_path(addr: SocketAddr, file: &Path) -> Option<String> {
    let meta = file.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 512 || addr.ip() != std::net::Ipv4Addr::LOCALHOST {
        return None;
    }
    let info = fs::read_to_string(file).ok()?;
    let mut lines = info.lines();
    if lines.next()?.parse::<u16>().ok()? != addr.port() {
        return None;
    }
    let path = lines.next()?;
    let id = path.strip_prefix("/devtools/browser/")?;
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return None;
    }
    Some(path.into())
}

pub(super) async fn test(addr: SocketAddr, file: &Path) -> Result<String, &'static str> {
    const DENIED: &str = "Chrome 未授权或连接已关闭，请在浏览器中确认调试请求";
    let path = session_path(addr, file)
        .ok_or("请核对端口，或在 Chrome 的 chrome://inspect/#remote-debugging 中启用远程调试")?;
    let stream = TcpStream::connect(addr)
        .await
        .map_err(|_| super::UNREACHABLE)?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(LIMIT))
        .max_frame_size(Some(LIMIT));
    let (mut socket, _) =
        client_async_with_config(format!("ws://{addr}{path}"), stream, Some(config))
            .await
            .map_err(|_| DENIED)?;
    socket
        .send(Message::text(r#"{"id":1,"method":"Browser.getVersion"}"#))
        .await
        .map_err(|_| DENIED)?;
    while let Some(reply) = socket.next().await {
        if let Message::Text(text) = reply.map_err(|_| DENIED)? {
            let value: serde_json::Value =
                serde_json::from_str(&text).map_err(|_| INVALID_RESPONSE)?;
            if value["id"] == 1 {
                let _ = socket.close(None).await;
                return value["result"]["product"]
                    .as_str()
                    .filter(|v| !v.is_empty() && v.len() <= 100)
                    .map(str::to_owned)
                    .ok_or(INVALID_RESPONSE);
            }
        }
    }
    Err(DENIED)
}
