use super::*;
use crate::{db, models::schedule::Plan, services::archive};

fn daytime() -> chrono::DateTime<chrono::Utc> {
    "2026-12-19T08:00:00Z".parse().unwrap()
}

#[test]
fn mixed_queue_rotates_five_by_attempt_and_excludes_finished() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let author = account::follow(data, "https://x.com/Example", "", "")?;
    let db = db::open(data)?;
    db.execute_batch("INSERT INTO articles(article_id,source_url,author_handle,author_name,title,body,content_state,archive_root,relative_dir,published_ms)
        VALUES('10','https://x.com/example/status/10','@example','示例','长文','正文','full','根目录','10',1);")?;
    for id in 11..=16 {
        db.execute("INSERT INTO short_posts(post_id,payload) VALUES(?1,json_object('author',json_object('handle','Example'),'published_ms',2))",[id.to_string()])?;
    }
    let mut plan = Plan {
        enabled: true,
        ..Plan::default()
    };
    plan.post.enabled = true;
    plan.post.collector = PostCollector::XBrowser;
    let ids = || -> ImportResult<Vec<String>> {
        Ok(batch(data, &plan, DAY)?.into_iter().map(|x| x.id).collect())
    };
    replies::save(data, "11", 20, Some(2), false, &[])?;
    replies::save(data, "12", 10, Some(0), false, &[])?;
    assert_eq!(ids()?, ["10", "13", "14", "15", "16"]);
    replies::failure(data, "10", 30, "超时")?;
    replies::save(data, "13", 40, None, true, &[])?;
    assert_eq!(ids()?, ["14", "15", "16", "12", "11"]);
    replies::save(data, "14", 50, None, true, &[])?;
    assert_eq!(ids()?, ["15", "16", "12", "11", "10"]);
    // 只剩一篇长文和一篇短文时，反复检查不会推进时间或提前重采。
    for id in ["11", "12", "15"] {
        replies::save(data, id, DAY, None, true, &[])?;
    }
    let first = 100;
    replies::save(data, "10", first, Some(2), false, &[])?;
    replies::save(data, "16", first, Some(0), false, &[])?;
    let six_hours = 21_600_000;
    for elapsed in [3_600_000, six_hours - 1, six_hours] {
        assert!(batch(data, &plan, first + elapsed)?.is_empty());
    }
    let due = batch(data, &plan, first + six_hours + 1)?;
    assert_eq!(
        due.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(),
        ["10", "16"]
    );
    account::set_collection_enabled(data, author, false)?;
    assert!(batch(data, &plan, first + six_hours + 1)?.is_empty());
    account::set_collection_enabled(data, author, true)?;
    let hour = 3_600_000;
    assert!(!finished(Some(1), 18 * hour));
    assert!(finished(Some(1), 18 * hour + 1));

    // 延迟到次日检查：恰好在第 12 小时成功的长文、以及第 15 小时成功的短文都无需补采。
    replies::save(data, "10", 1 + 12 * hour, Some(2), false, &[])?;
    replies::save(data, "16", 2 + 15 * hour, Some(0), false, &[])?;
    replies::save(data, "11", 2 + 12 * hour - 1, None, false, &[])?;
    replies::save(data, "12", 2, None, false, &[])?;
    replies::failure(data, "12", 2 + 16 * hour, "超时")?;
    assert_eq!(ids()?, ["11", "12"]);
    assert_eq!(ids()?, ["11", "12"]);
    for (id, last) in [("10", 1 + 12 * hour), ("16", 2 + 15 * hour)] {
        let state: (bool, i64) = db.query_row(
            "SELECT finished,last_attempt_ms FROM x_reply_scans WHERE root_id=?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert_eq!(state, (true, last));
    }
    Ok(())
}

#[tokio::test]
async fn idle_poll_finishes_overdue_threads_even_when_count_is_unchanged() -> ImportResult<()> {
    for previous in [None, Some(8)] {
        let dir = tempfile::tempdir()?;
        let data = dir.path();
        account::follow(data, "https://x.com/example", "", "")?;
        let listener = archive::mock_browser(data)?;
        let (settings, mut config) = browser::configuration(data)?;
        config.plan.post.enabled = true;
        config.plan.post.collector = PostCollector::XBrowser;
        schedule::save(data, settings.clone(), config.plan)?;
        let db = db::open(data)?;
        db.execute("INSERT INTO short_posts(post_id,payload) VALUES('100',json_object('author',json_object('handle','example'),'published_ms',1))",[])?;
        if previous.is_some() {
            replies::save(data, "100", 2, previous, false, &[])?;
        }
        let midnight = || daytime() + chrono::TimeDelta::hours(7);
        tokio::time::timeout(Duration::from_secs(2), idle(data, None, midnight)).await??;
        let server = std::thread::spawn(move || archive::serve_replies(&listener, "100"));
        tokio::time::timeout(Duration::from_secs(10), idle(data, None, daytime)).await??;
        server.join().unwrap();
        let result = list(data, "100")?;
        assert_eq!(result.success, Some(true));
        assert_eq!(result.posts.len(), usize::from(previous.is_none()));
        let n:i64=db.query_row("SELECT count(*) FROM x_reply_scans WHERE finished=1 AND last_attempt_ms>2 AND platform_count=8",[],|r|r.get(0))?;
        assert_eq!(n, 1);
        assert!(browser::try_idle(&settings)?.is_some());
    }
    Ok(())
}

#[tokio::test]
async fn waiting_task_takes_priority_over_another_idle_batch() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let _listener = archive::mock_browser(dir.path())?;
    let settings = browser::load(dir.path())?;
    let idle = browser::try_idle(&settings)?.unwrap();
    let mut normal = Box::pin(browser::acquire(&settings, || true, || true));
    assert!(tokio::time::timeout(Duration::from_millis(10), &mut normal)
        .await
        .is_err());
    assert!(idle.should_yield());
    drop(idle);
    assert!(browser::try_idle(&settings)?.is_none());
    let owner = tokio::time::timeout(Duration::from_secs(2), normal)
        .await??
        .unwrap();
    assert!(browser::try_idle(&settings)?.is_none());
    drop(owner);
    assert!(browser::try_idle(&settings)?.is_some());
    Ok(())
}

fn serve_reply_sequence(listener: &std::net::TcpListener, fail_after_recency: bool) {
    use serde_json::{json, Value};
    use std::collections::VecDeque;
    use std::io::{BufRead, BufReader, Write};
    use tokio_tungstenite::tungstenite::{accept, Message};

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
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut ws = accept(stream).unwrap();
    let mut bodies: VecDeque<String> = VecDeque::new();
    let mut req_seq = 0usize;
    let mut menu_open = false;
    let mut recency_sent = false;
    let mut second_sent = false;

    let reply_json = |id: &str, created_at: &str| {
        json!({
            "rest_id": id,
            "legacy": {
                "conversation_id_str": "200",
                "in_reply_to_status_id_str": "200",
                "created_at": created_at,
                "full_text": format!("回帖 {id}")
            },
            "core": {"user_results": {"result": {"core": {"screen_name": "Reader", "name": "读者"}}}}
        })
    };
    let send_api = |ws: &mut tokio_tungstenite::tungstenite::WebSocket<std::net::TcpStream>,
                    bodies: &mut VecDeque<String>,
                    req_seq: &mut usize,
                    mode: &str,
                    body: Value| {
        *req_seq += 1;
        let rid = format!("req-{req_seq}");
        let api = format!(
            "https://x.com/i/api/graphql/key/TweetDetail?variables=%7B%22focalTweetId%22%3A%22200%22%2C%22rankingMode%22%3A%22{mode}%22%7D"
        );
        bodies.push_back(body.to_string());
        for (method, params) in [
            (
                "Network.requestWillBeSent",
                json!({"requestId": rid, "request": {"url": api}}),
            ),
            (
                "Network.responseReceived",
                json!({"requestId": rid, "response": {"url": api, "status": 200}}),
            ),
            ("Network.loadingFinished", json!({"requestId": rid})),
        ] {
            ws.send(Message::text(
                json!({"sessionId": "s1", "method": method, "params": params}).to_string(),
            ))
            .unwrap();
        }
    };

    loop {
        let request: Value = serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
        let method = request["method"].as_str().unwrap();
        let params = &request["params"];
        let result = match method {
            "Target.createTarget" => json!({"targetId": "t1"}),
            "Target.attachToTarget" => json!({"sessionId": "s1"}),
            "Network.enable" => json!({}),
            "Page.navigate" => {
                let first = json!({"data":{"threaded_conversation_with_injections_v2":{"instructions":[
                    {"type":"TimelineAddEntries","entries":[
                        {"content":{"itemContent":{"itemType":"TimelineTweet","tweet_results":{"result":{"rest_id":"200","legacy":{"reply_count":10}}}}}},
                        {"content":{"itemContent":{"itemType":"TimelineTweet","tweet_results":{"result":reply_json("201","Wed Jan 01 12:00:00 +0000 2025")}}}},
                        {"content":{"cursorType":"Bottom","value":"rel-next"}}
                    ]}
                ]}}});
                send_api(&mut ws, &mut bodies, &mut req_seq, "Relevance", first);
                json!({"frameId": "f1", "loaderId": "l1"})
            }
            "Page.getFrameTree" => {
                json!({"frameTree": {"frame": {"url": "https://x.com/i/status/200", "loaderId": "l1"}}})
            }
            "Page.createIsolatedWorld" => json!({"executionContextId": 1}),
            "Network.getResponseBody" => {
                json!({"body": bodies.pop_front().unwrap(), "base64Encoded": false})
            }
            "Runtime.evaluate" => {
                let expr = params["expression"].as_str().unwrap();
                if expr.contains("aria-haspopup=menu") {
                    menu_open = true;
                    json!({"result": {"value": true}})
                } else if expr.contains("[role=menuitem]") {
                    assert!(menu_open);
                    if !recency_sent {
                        recency_sent = true;
                        let entries = if fail_after_recency {
                            json!([
                                {"content":{"itemContent":{"itemType":"TimelineTweet","tweet_results":{"result":reply_json("203","Wed Jan 01 18:00:00 +0000 2025")}}}},
                                {"content":{"cursorType":"Bottom","value":"rec-next"}}
                            ])
                        } else {
                            json!([
                                {"content":{"itemContent":{"itemType":"TimelineTweet","tweet_results":{"result":reply_json("203","Wed Jan 01 18:00:00 +0000 2025")}}}},
                                {"content":{"itemContent":{"itemType":"TimelineTweet","tweet_results":{"result":reply_json("202","Wed Jan 01 17:00:00 +0000 2025")}}}},
                                {"content":{"cursorType":"Bottom","value":"rec-next"}}
                            ])
                        };
                        let rec = json!({"data":{"threaded_conversation_with_injections_v2":{"instructions":[
                            {"type":"TimelineAddEntries","entries": entries}
                        ]}}});
                        send_api(&mut ws, &mut bodies, &mut req_seq, "Recency", rec);
                    }
                    json!({"result": {"value": true}})
                } else if expr.contains("scrollTo") {
                    if fail_after_recency && !second_sent {
                        second_sent = true;
                        send_api(
                            &mut ws,
                            &mut bodies,
                            &mut req_seq,
                            "Recency",
                            json!({"errors": [{"message": "rate limit"}]}),
                        );
                    }
                    json!({"result": {"value": false}})
                } else {
                    json!({"result": {"value": {"blocked": false, "visible": true}}})
                }
            }
            "Target.closeTarget" => json!({"success": true}),
            _ => panic!("unexpected CDP command: {method}"),
        };
        ws.send(Message::text(
            json!({"id": request["id"], "result": result}).to_string(),
        ))
        .unwrap();
        if method == "Target.closeTarget" {
            break;
        }
    }
    assert!(recency_sent, "必须切换到 Recent 排序");
}

#[tokio::test]
async fn idle_poll_switches_to_recent_and_stops_at_saved_latest_ms() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    account::follow(data, "https://x.com/example", "", "")?;
    let listener = archive::mock_browser(data)?;
    let (settings, mut config) = browser::configuration(data)?;
    config.plan.post.enabled = true;
    config.plan.post.collector = PostCollector::XBrowser;
    schedule::save(data, settings, config.plan)?;
    let db = db::open(data)?;
    db.execute("INSERT INTO short_posts(post_id,payload) VALUES('200',json_object('author',json_object('handle','example'),'published_ms',1))", [])?;
    let cutoff = chrono::DateTime::parse_from_str(
        "Wed Jan 01 17:00:00 +0000 2025",
        "%a %b %d %H:%M:%S %z %Y",
    )
    .unwrap()
    .timestamp_millis();
    replies::save(
        data,
        "200",
        2,
        Some(5),
        false,
        &[crate::models::short_post::ShortPost {
            id: "202".into(),
            url: "https://x.com/reader/status/202".into(),
            text: "旧评论".into(),
            published_ms: cutoff,
            author: crate::models::short_post::PostAuthor {
                handle: "reader".into(),
                name: "读者".into(),
                url: None,
            },
            media: vec![],
            metrics: Default::default(),
            replying_to: Some(crate::models::short_post::ReplyTarget {
                handle: None,
                post_id: Some("200".into()),
                url: None,
            }),
            quote: None,
            reposted_by: None,
        }],
    )?;

    let server = std::thread::spawn(move || serve_reply_sequence(&listener, false));
    tokio::time::timeout(Duration::from_secs(15), idle(data, None, daytime)).await??;
    server.join().unwrap();

    let listed = list(data, "200")?;
    assert_eq!(listed.success, Some(true));
    let ids: Vec<_> = listed.posts.iter().map(|p| p.id.as_str()).collect();
    assert!(ids.contains(&"202"));
    assert!(ids.contains(&"203"));
    let count: i64 = db.query_row(
        "SELECT platform_count FROM x_reply_scans WHERE root_id='200' AND finished=1",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(count, 10);
    Ok(())
}

#[tokio::test]
async fn idle_poll_keeps_saved_pages_when_later_page_fails() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    account::follow(data, "https://x.com/example", "", "")?;
    let listener = archive::mock_browser(data)?;
    let (settings, mut config) = browser::configuration(data)?;
    config.plan.post.enabled = true;
    config.plan.post.collector = PostCollector::XBrowser;
    schedule::save(data, settings, config.plan)?;
    let db = db::open(data)?;
    db.execute("INSERT INTO short_posts(post_id,payload) VALUES('200',json_object('author',json_object('handle','example'),'published_ms',1))", [])?;

    let server = std::thread::spawn(move || serve_reply_sequence(&listener, true));
    tokio::time::timeout(Duration::from_secs(15), idle(data, None, daytime)).await??;
    server.join().unwrap();

    let listed = list(data, "200")?;
    assert_eq!(listed.success, Some(false));
    let ids: Vec<_> = listed.posts.iter().map(|p| p.id.as_str()).collect();
    assert!(ids.contains(&"201"));
    assert!(ids.contains(&"203"));
    let row: (Option<i64>, i64) = db.query_row(
        "SELECT platform_count, finished FROM x_reply_scans WHERE root_id='200'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    assert_eq!(row, (None, 0));
    Ok(())
}
