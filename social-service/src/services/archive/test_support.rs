use crate::models::ImportResult;
use serde_json::{json, Value};
use std::path::Path;
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    time::Duration,
};
use tokio_tungstenite::tungstenite::{accept, Message};

// No browser or external traffic. Exercise the entire job, including tab ownership,
// cleanup on rejection, publication, database visibility and repeat collection.
pub fn mock_browser(data: &Path) -> ImportResult<TcpListener> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let settings = serde_json::from_value(
        json!({"active":"docker", "localUrl":"http://127.0.0.1:1", "dockerUrl":format!("http://{addr}")}),
    )?;
    crate::services::schedule::save(data, settings, Default::default())?;
    Ok(listener)
}

// Deliver column fixtures through the same browser events as a real tab, never via DOM rows.
fn column_response(url: &str, page: &Value, scrolled: bool) -> Option<(String, String)> {
    let mut variables = json!({"userId":"42"});
    if scrolled {
        variables["cursor"] = json!("next");
    }
    let handle = url.split('/').nth(3).unwrap();
    let mut entries: Vec<_> = page["tweets"].as_array()?.iter().cloned().map(|mut tweet| {
        let core = json!({"user_results":{"result":{"rest_id":"42","core":{"screen_name":handle}}}});
        if tweet["__typename"] == "TweetPreviewDisplay" {
            tweet["tweet"]["core"] = core;
        } else {
            tweet["core"] = core;
        }
        json!({"content":{"entryType":"TimelineTimelineItem","itemContent":{"itemType":"TimelineTweet","tweet_results":{"result":tweet}}}})
    }).collect();
    if page.get("after_scroll").is_some() {
        entries.push(json!({"content":{"entryType":"TimelineTimelineCursor","cursorType":"Bottom","value":"next"}}));
    }
    let add = json!({"type":"TimelineAddEntries","entries":entries});
    let body = json!({"data":{"user":{"result":{"timeline":{"timeline":{"instructions":[add]}}}}}});
    Some((
        format!("https://x.com/i/api/graphql/key/UserArticlesTweets?variables={variables}"),
        body.to_string(),
    ))
}

pub fn serve_tab(listener: &TcpListener, url: &str, row: Value) {
    assert!(!serve_window(listener, url, &row), "长文必须复用原帖页");
}

#[cfg(test)]
pub(crate) fn serve_replies(listener: &TcpListener, id: &str) {
    assert!(serve_window(
        listener,
        &format!("https://x.com/i/status/{id}"),
        &Value::Null
    ));
}

fn serve_window(listener: &TcpListener, expected: &str, fixture: &Value) -> bool {
    let mut replies = false;
    let mut url = expected.to_owned();
    let mut row = fixture.clone();
    let (mut http, _) = listener.accept().unwrap();
    for line in BufReader::new(&http).lines() {
        if line.unwrap().is_empty() {
            break;
        }
    }
    let meta = json!({"Browser":"Chrome/156","Protocol-Version":"1.3","webSocketDebuggerUrl":"ws://localhost:9222/devtools/browser/session"});
    write!(http, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{meta}").unwrap();
    drop(http);
    let (stream, _) = listener.accept().unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(6)))
        .unwrap();
    let mut ws = accept(stream).unwrap();
    let mut navigations = 0;
    let mut captured = 0;
    let mut scrolled = false;
    let mut response = None;
    let mut watching = false;
    loop {
        let request: Value = serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
        let method = request["method"].as_str().unwrap();
        let params = &request["params"];
        let result = match method {
            "Target.createTarget" => {
                assert_eq!(params["url"], "about:blank");
                replies = params["newWindow"] == true;
                if !replies {
                    assert_eq!(params["background"], false);
                }
                json!({"targetId":"owned"})
            }
            "Target.attachToTarget" => {
                assert_eq!(params["targetId"], "owned");
                json!({"sessionId":"own-session"})
            }
            "Network.enable" => {
                assert!(
                    replies
                        || url.ends_with("/articles")
                        || url.starts_with("https://x.com/") && url.contains("/status/")
                );
                watching = true;
                json!({})
            }
            "Page.navigate" => {
                if replies || url.contains("/status/") && row.get("article_response").is_none() {
                    if !replies {
                        assert_eq!(params["url"], url);
                    }
                    url = params["url"].as_str().unwrap().to_owned();
                    let id = url.rsplit('/').next().unwrap();
                    if fixture.is_null() {
                        assert_eq!(url, expected);
                    }
                    let reply = json!({"rest_id":"9011","legacy":{"conversation_id_str":id,"in_reply_to_status_id_str":id,"created_at":"Wed Jan 01 00:00:01 +0000 2025","full_text":"测试回帖"},"core":{"user_results":{"result":{"core":{"screen_name":"Reader","name":"读者"}}}}});
                    row["article_response"] = json!({"data":{"threaded_conversation_with_injections_v2":{"instructions":[
                        {"type":"TimelineAddEntries","entries":[{"content":{"itemContent":{"itemType":"TimelineTweet","tweet_results":{"result":{"rest_id":id,"legacy":{"reply_count":8}}}}}},{"content":{"items":[{"item":{"itemContent":{"itemType":"TimelineTweet","tweet_results":{"result":reply}}}}]}}]},
                        {"type":"TimelineTerminateTimeline","direction":"Bottom"}
                    ]}}});
                } else {
                    assert_eq!(params["url"], url);
                }
                navigations += 1;
                if let Some(body) = row.get("article_response").filter(|_| watching || replies) {
                    assert!(watching, "watch detail responses before navigation");
                    response = Some(body.to_string());
                    let post = url.rsplit('/').next().unwrap();
                    let api = row["article_response_url"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| {
                            format!("https://x.com/i/api/graphql/key/TweetDetail?variables=%7B%22focalTweetId%22%3A%22{post}%22%7D")
                        });
                    for (method, params) in [
                        (
                            "Network.requestWillBeSent",
                            json!({"requestId":"detail","request":{"url":api}}),
                        ),
                        (
                            "Network.responseReceived",
                            json!({"requestId":"detail","response":{"url":api,"status":200}}),
                        ),
                        ("Network.loadingFinished", json!({"requestId":"detail"})),
                    ] {
                        ws.send(Message::text(
                            json!({"sessionId":"own-session","method":method,"params":params})
                                .to_string(),
                        ))
                        .unwrap();
                    }
                }
                json!({"frameId":"frame","loaderId":"loader"})
            }
            "Page.getFrameTree" => {
                json!({"frameTree":{"frame":{"url":url,"loaderId":"loader"}}})
            }
            "Page.createIsolatedWorld" => json!({"executionContextId":3}),
            "Network.getResponseBody" => {
                json!({"body": response.take().unwrap(), "base64Encoded":row["unreadable_response"]==true})
            }
            "Runtime.evaluate" => {
                assert_eq!(request["sessionId"], "own-session");
                assert_eq!(params["contextId"], 3);
                let expression = params["expression"].as_str().unwrap();
                if row.get("tweets").is_some() {
                    if expression.starts_with("window.scrollBy") {
                        assert_eq!(captured, 1, "capture the bad entry before scrolling");
                        scrolled = true;
                    }
                    let page = if scrolled { &row["after_scroll"] } else { &row };
                    if let Some((api, body)) =
                        column_response(&url, page, scrolled).filter(|_| response.is_none())
                    {
                        response = Some(body);
                        for (event, mut params) in [
                            ("Network.requestWillBeSent", json!({"request":{"url":api}})),
                            (
                                "Network.responseReceived",
                                json!({"response":{"url":api,"status":200}}),
                            ),
                            ("Network.loadingFinished", json!({})),
                        ] {
                            params["requestId"] = json!(request["id"].to_string());
                            ws.send(Message::text(
                                json!({"sessionId":"own-session","method":event,"params":params})
                                    .to_string(),
                            ))
                            .unwrap();
                        }
                    }
                    json!({"result":{"value":{"empty":false,"loading":false,"error":page["error"]}}})
                } else if expression.contains("maxBytes") && row.get("download").is_some() {
                    assert!(
                        !expression.contains("video.twimg.com"),
                        "browser must not download video"
                    );
                    if expression.contains("/media/KEEP") {
                        assert_eq!(row["initial"], true, "must not re-download saved media");
                        json!({"result":{"value":{"data":"/9j/2Q=="}}})
                    } else {
                        assert!(expression.contains("/media/NEW"));
                        if row["fail_third"] == true && expression.contains("/media/NEW3") {
                            json!({"result":{"value":{"reason":"下载超时"}}})
                        } else {
                            json!({"result":{"value":row["download"]}})
                        }
                    }
                } else {
                    json!({"result":{"value":row}})
                }
            }
            "Page.captureScreenshot" => {
                captured += 1;
                assert_ne!(row["paywall"], true);
                assert_eq!(request["sessionId"], "own-session");
                assert_eq!(params["captureBeyondViewport"], false);
                json!({"data":"/9j/2Q=="})
            }
            "Target.closeTarget" => {
                assert_eq!(params["targetId"], "owned");
                if let Some(marker) = row["closed_marker"].as_str() {
                    std::fs::write(marker, "owned").unwrap();
                }
                json!({"success":true})
            }
            _ => panic!("unexpected CDP command: {method}"),
        };
        ws.send(Message::text(
            json!({"id":request["id"],"result":result}).to_string(),
        ))
        .unwrap();
        if method == "Target.closeTarget" {
            break;
        }
    }
    assert_eq!(navigations, 1);
    replies
}
