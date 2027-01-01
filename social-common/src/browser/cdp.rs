//! One outstanding command, one owned target. No discovery or auto-attach.
use super::{browser_version, chrome, direct, endpoint, Browser, Settings};
use crate::models::ImportResult;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{collections::VecDeque, path::Path, time::Duration};
use tokio::{
    net::TcpStream,
    time::{timeout, timeout_at, Instant},
};
use tokio_tungstenite::{client_async, tungstenite::Message, WebSocketStream};

// Observe only matching requests, in request order. Never issue a nested CDP call.
struct Request {
    id: String,
    url: String,
    ok: bool,
    finished: bool,
}

struct Watch {
    matches: Box<dyn Fn(&str) -> bool + Send + Sync>,
    required: bool,
    requests: VecDeque<Request>,
}

impl Watch {
    fn event(&mut self, event: &Value) {
        let p = &event["params"];
        let Some(id) = p["requestId"].as_str() else {
            return;
        };
        let method = event["method"].as_str().unwrap_or_default();
        if method == "Network.requestWillBeSent" {
            if let Some(url) = p["request"]["url"].as_str().filter(|s| (self.matches)(s)) {
                self.requests.push_back(Request {
                    id: id.into(),
                    url: url.into(),
                    ok: false,
                    finished: false,
                });
            }
            return;
        }
        let Some(req) = self.requests.iter_mut().find(|r| r.id == id) else {
            return;
        };
        match method {
            "Network.responseReceived" => {
                req.ok = p["response"]["status"].as_f64() == Some(200.0)
                    && p["response"]["url"] == req.url;
            }
            "Network.loadingFinished" => req.finished = true,
            "Network.loadingFailed" => {
                req.finished = true;
                req.ok = false;
            }
            _ => {}
        }
    }
}

pub struct Tab {
    socket: WebSocketStream<TcpStream>,
    sequence: u64,
    target: String,
    session: Option<String>,
    world: Option<u64>,
    network: Option<Watch>,
}

impl Tab {
    pub async fn open(settings: Settings, port_file: Option<&Path>) -> ImportResult<Self> {
        // X leaves media as empty colored frames in a background tab.
        Self::open_target(
            settings,
            port_file,
            json!({"url":"about:blank","background":false}),
        )
        .await
    }

    /// Own a visible window instead of adding a tab to the user's existing window.
    pub async fn open_window(settings: Settings, port_file: Option<&Path>) -> ImportResult<Self> {
        Self::open_target(
            settings,
            port_file,
            json!({"url":"about:blank","newWindow":true,"width":1080,"height":900}),
        )
        .await
    }

    async fn open_target(
        settings: Settings,
        port_file: Option<&Path>,
        params: Value,
    ) -> ImportResult<Self> {
        let addr = endpoint(match settings.active {
            Browser::Local => &settings.local_url,
            Browser::Docker => &settings.docker_url,
        })?;
        let path = match timeout(Duration::from_secs(5), direct(addr))
            .await
            .map_err(|_| "浏览器连接超时")??
        {
            Some(bytes) => {
                // Never follow the host advertised by a remote debugging proxy.
                let version = browser_version(&bytes)?;
                let url = url::Url::parse(&version.socket).map_err(|_| super::INVALID_RESPONSE)?;
                url.path().to_owned()
            }
            None if settings.active == Browser::Local => port_file
                .and_then(|path| chrome::session_path(addr, path))
                .ok_or(super::INVALID_RESPONSE)?,
            None => return Err(super::INVALID_RESPONSE.into()),
        };
        let stream = TcpStream::connect(addr)
            .await
            .map_err(|_| super::UNREACHABLE)?;
        let (socket, _) = timeout(
            Duration::from_secs(30),
            client_async(format!("ws://{addr}{path}"), stream),
        )
        .await
        .map_err(|_| "等待浏览器授权超时")?
        .map_err(|_| "无法建立 CDP 会话，请检查浏览器授权和端口映射")?;
        let mut tab = Self {
            socket,
            sequence: 0,
            target: String::new(),
            session: None,
            world: None,
            network: None,
        };
        let created = tab.call("Target.createTarget", params).await?;
        tab.target = created["targetId"]
            .as_str()
            .ok_or("未获得采集标签页")?
            .to_owned();
        Ok(tab)
    }

    async fn call(&mut self, method: &str, params: Value) -> ImportResult<Value> {
        self.sequence += 1;
        let id = self.sequence;
        let mut msg = json!({"id":id,"method":method,"params":params});
        if let Some(session) = &self.session {
            msg["sessionId"] = json!(session);
        }
        // Never include protocol errors, page output or the session URL in diagnostics.
        let reply = timeout(Duration::from_secs(25), async {
            self.socket
                .send(Message::text(msg.to_string()))
                .await
                .ok()?;
            while let Some(Ok(message)) = self.socket.next().await {
                let Message::Text(text) = message else {
                    continue;
                };
                let mut data: Value = serde_json::from_str(&text).ok()?;
                if data["id"] == id {
                    return data.as_object_mut()?.remove("result");
                }
                if let Some(watch) = &mut self.network {
                    if data["sessionId"].as_str() == self.session.as_deref() {
                        watch.event(&data);
                    }
                }
            }
            None
        })
        .await
        .map_err(|_| format!("浏览器操作超时：{method}"))?;
        reply.ok_or_else(|| format!("浏览器操作失败：{method}，请检查连接或页面是否关闭").into())
    }

    /// Register before navigation. Only matching requests on this tab are retained.
    pub fn watch_responses(&mut self, matches: impl Fn(&str) -> bool + Send + Sync + 'static) {
        self.watch(matches, true);
    }

    /// An optional watcher never delays navigation or drains slow bodies at the expense of the page.
    pub fn watch_optional_responses(
        &mut self,
        matches: impl Fn(&str) -> bool + Send + Sync + 'static,
    ) {
        self.watch(matches, false);
    }

    fn watch(&mut self, matches: impl Fn(&str) -> bool + Send + Sync + 'static, required: bool) {
        self.network = Some(Watch {
            matches: Box::new(matches),
            required,
            requests: VecDeque::new(),
        });
    }

    /// Drain required responses in request order, or finished optional responses within a short budget.
    /// A missing body means failed, non-200 or unreadable.
    pub async fn responses(&mut self) -> Vec<(String, Option<String>)> {
        let mut responses = vec![];
        let budget = Instant::now() + Duration::from_millis(500);
        while let Some(watch) = &mut self.network {
            let required = watch.required;
            let next = if required {
                watch.requests.pop_front_if(|r| r.finished)
            } else if Instant::now() < budget {
                let index = watch.requests.iter().position(|r| r.finished);
                index.and_then(|i| watch.requests.remove(i))
            } else {
                None
            };
            let Some(req) = next else { break };
            let get = self.response_body(&req, false);
            let body = if required {
                get.await
            } else {
                timeout_at(budget, get).await.ok().flatten()
            };
            responses.push((req.url, body));
        }
        responses
    }

    /// Consume only the completed head, so callers can retain it before reading later bodies.
    pub async fn next_required_response(&mut self) -> Option<(String, Option<String>)> {
        let watch = self.network.as_mut().filter(|watch| watch.required)?;
        let req = watch.requests.pop_front_if(|req| req.finished)?;
        let body = self.response_body(&req, true).await;
        Some((req.url, body))
    }

    async fn response_body(&mut self, req: &Request, decode: bool) -> Option<String> {
        use base64::{engine::general_purpose::STANDARD, Engine};
        if !req.ok {
            return None;
        }
        let reply = self
            .call("Network.getResponseBody", json!({"requestId":req.id}))
            .await
            .ok()?;
        let body = reply["body"].as_str()?;
        match reply["base64Encoded"].as_bool()? {
            false => Some(body.to_owned()),
            true if decode => String::from_utf8(STANDARD.decode(body).ok()?).ok(),
            true => None,
        }
    }

    /// Continue reading an existing page in request order after best-effort media capture.
    pub fn require_responses(&mut self) -> ImportResult<()> {
        self.network
            .as_mut()
            .ok_or("未能启用浏览器响应监听")?
            .required = true;
        Ok(())
    }

    pub fn responses_pending(&self) -> bool {
        self.network
            .as_ref()
            .is_some_and(|w| !w.requests.is_empty())
    }

    pub async fn navigate(&mut self, url: &str) -> ImportResult<()> {
        self.world = None;
        if self.session.is_none() {
            let attached = self
                .call(
                    "Target.attachToTarget",
                    json!({"targetId":self.target,"flatten":true}),
                )
                .await?;
            self.session = Some(
                attached["sessionId"]
                    .as_str()
                    .ok_or("无法连接采集标签页")?
                    .to_owned(),
            );
        }
        if let Some(watch) = &self.network {
            let required = watch.required;
            let result = if required {
                self.call("Network.enable", json!({})).await
            } else {
                timeout(
                    Duration::from_millis(750),
                    self.call("Network.enable", json!({})),
                )
                .await
                .unwrap_or_else(|_| Err("未能启用浏览器响应监听".into()))
            };
            if required {
                result?;
            } else if result.is_err() {
                self.network = None;
            }
        }
        let nav = self.call("Page.navigate", json!({"url":url})).await?;
        if nav["errorText"].is_string() || nav["isDownload"] == true {
            return Err("无法加载 X 原帖，请检查浏览器网络".into());
        }
        let frame = nav["frameId"].as_str().ok_or("未取得文章页面")?;
        // Page.navigate returns before the new document is committed.
        for _ in 0..80 {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let tree = self.call("Page.getFrameTree", json!({})).await?;
            let current = &tree["frameTree"]["frame"];
            if current["loaderId"] != nav["loaderId"] || current["url"] == "about:blank" {
                continue;
            }
            let world = self
                .call(
                    "Page.createIsolatedWorld",
                    json!({"frameId":frame,"worldName":"article-reader"}),
                )
                .await?;
            self.world = Some(
                world["executionContextId"]
                    .as_u64()
                    .ok_or("无法建立页面读取环境")?,
            );
            return Ok(());
        }
        Err("等待 X 原帖加载超时".into())
    }

    pub async fn evaluate(&mut self, expression: String) -> ImportResult<Value> {
        let mut response = self
            .call(
                "Runtime.evaluate",
                json!({"expression":expression,"contextId":self.world,
            "returnByValue":true,"awaitPromise":true,"silent":true}),
            )
            .await?;
        if response.get("exceptionDetails").is_some() {
            return Err("文章页面结构发生变化，无法读取".into());
        }
        Ok(response["result"]["value"].take())
    }

    /// Best effort, only on the attached collection target, before closing it.
    pub async fn screenshot(&mut self) -> Option<Vec<u8>> {
        use base64::{engine::general_purpose::STANDARD, Engine};
        self.session.as_ref()?;
        let result = timeout(
            Duration::from_secs(5),
            self.call(
                "Page.captureScreenshot",
                json!({
                    "format":"jpeg", "quality":80, "captureBeyondViewport":false
                }),
            ),
        )
        .await
        .ok()?
        .ok()?;
        let bytes = STANDARD.decode(result["data"].as_str()?).ok()?;
        bytes.starts_with(&[0xff, 0xd8, 0xff]).then_some(bytes)
    }

    pub async fn close(mut self) -> ImportResult<()> {
        self.session = None;
        let result = self
            .call("Target.closeTarget", json!({"targetId":self.target}))
            .await?;
        if result["success"] != true {
            return Err("未能关闭本次采集标签页".into());
        }
        let _ = self.socket.close(None).await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_finished_http_200_requests_are_readable() {
        for (status, failed) in [(200, false), (200, true), (429, false), (503, false)] {
            let mut watch = Watch {
                matches: Box::new(|s| s == "wanted"),
                required: true,
                requests: VecDeque::new(),
            };
            for url in ["other", "wanted"] {
                watch.event(&json!({"method":"Network.requestWillBeSent","params":{"requestId":url,"request":{"url":url}}}));
            }
            assert_eq!(watch.requests.len(), 1);
            watch.event(&json!({"method":"Network.responseReceived","params":{"requestId":"wanted","response":{"url":"wanted","status":status}}}));
            assert!(!watch.requests[0].finished);
            let method = if failed {
                "Network.loadingFailed"
            } else {
                "Network.loadingFinished"
            };
            watch.event(&json!({"method":method,"params":{"requestId":"wanted"}}));
            assert!(watch.requests[0].finished);
            assert_eq!(watch.requests[0].ok, status == 200 && !failed);
        }
    }
}
