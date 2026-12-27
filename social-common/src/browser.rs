use crate::models::browser::{Browser, Settings};
use serde::Deserialize;
use std::{net::SocketAddr, path::Path, time::Duration};
use tokio::time::timeout;
pub mod cdp;
mod chrome;
#[cfg(test)]
mod tests;

// Parse an authority, not an arbitrary request URL. Never resolve a hostname or
// accept credentials, paths, query strings or an ephemeral WebSocket address.
pub fn endpoint(url: &str) -> Result<SocketAddr, &'static str> {
    const INVALID: &str = "请输入本机 CDP 地址，例如 http://127.0.0.1:9222（不含路径或参数）";
    let addr = url.strip_prefix("http://").ok_or(INVALID)?;
    let addr = addr.strip_suffix('/').unwrap_or(addr);
    let socket: SocketAddr = match addr.strip_prefix("localhost:") {
        Some(port) => format!("127.0.0.1:{port}").parse(),
        None => addr.parse(),
    }
    .map_err(|_| INVALID)?;
    if !socket.ip().is_loopback() || socket.port() == 0 {
        return Err(INVALID);
    }
    Ok(socket)
}

const LIMIT: usize = 16 * 1024;
const UNREACHABLE: &str = "无法连接，请检查浏览器调试端口和地址";
const INVALID_RESPONSE: &str = "未检测到浏览器 CDP 服务，请确认端口是否正确";

async fn direct(addr: SocketAddr) -> Result<Option<Vec<u8>>, &'static str> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "无法初始化连接")?;
    let mut response = client
        .get(format!("http://{addr}/json/version"))
        .send()
        .await
        .map_err(|_| UNREACHABLE)?;
    if response.status() == 404 {
        return Ok(None);
    }
    if response.status() != 200 {
        return Err(INVALID_RESPONSE);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| INVALID_RESPONSE)? {
        if bytes.len() + chunk.len() > LIMIT {
            return Err(INVALID_RESPONSE);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(Some(bytes))
}

#[derive(Deserialize)]
struct Version {
    #[serde(rename = "Browser")]
    browser: String,
    #[serde(rename = "Protocol-Version")]
    protocol: String,
    #[serde(rename = "webSocketDebuggerUrl")]
    socket: String,
}

fn browser_version(bytes: &[u8]) -> Result<Version, &'static str> {
    let v: Version = serde_json::from_slice(bytes).map_err(|_| INVALID_RESPONSE)?;
    if v.browser.trim().is_empty()
        || v.browser.len() > 100
        || v.protocol.is_empty()
        || !url::Url::parse(&v.socket).is_ok_and(|url| {
            matches!(url.scheme(), "ws" | "wss")
                && url.host().is_some()
                && url
                    .path()
                    .strip_prefix("/devtools/browser/")
                    .is_some_and(|id| !id.is_empty())
        })
    {
        return Err(INVALID_RESPONSE);
    }
    Ok(v)
}

pub async fn check(settings: Settings, port_file: Option<&Path>) -> Result<String, &'static str> {
    let addr = endpoint(match settings.active {
        Browser::Local => &settings.local_url,
        Browser::Docker => &settings.docker_url,
    })?;
    let bytes = timeout(Duration::from_secs(5), direct(addr))
        .await
        .map_err(|_| "连接超时，请检查浏览器和调试端口")??;
    match (bytes, settings.active, port_file) {
        (Some(data), _, _) => Ok(browser_version(&data)?.browser),
        (None, Browser::Local, Some(file)) => {
            timeout(Duration::from_secs(30), chrome::test(addr, file))
                .await
                .map_err(|_| "等待 Chrome 授权超时，请重新测试")?
        }
        _ => Err(INVALID_RESPONSE),
    }
}
