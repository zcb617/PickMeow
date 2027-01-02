use super::*;
use crate::models::{browser::Browser, short_post::PostMetrics};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    sync::{mpsc, Arc},
    thread::{self, JoinHandle},
};
use tokio_tungstenite::tungstenite::{accept, Message};

pub(crate) fn post(id: &str, handle: &str, second: u32) -> Value {
    json!({"__typename":"Tweet","rest_id":id,
        "core":{"user_results":{"result":{"core":{"screen_name":handle,"name":"示例"}}}},
        "legacy":{"created_at":format!("Tue Dec 29 10:00:{second:02} +0000 2026"),"full_text":"正文"}})
}

fn item(value: Value) -> Value {
    json!({"itemType":"TimelineTweet","tweet_results":{"result":value}})
}

fn entry(value: Value) -> Value {
    json!({"content":{"entryType":"TimelineTimelineItem","itemContent":item(value)}})
}

fn payload(ops: Vec<Value>) -> Value {
    json!({"data":{"user":{"result":{"timeline_v2":{"timeline":{"instructions":ops}}}}}})
}

pub(crate) fn page(posts: Vec<Value>, end: bool) -> Value {
    let mut ops = vec![
        json!({"type":"TimelineAddEntries","entries":posts.into_iter().map(entry).collect::<Vec<_>>()}),
    ];
    if end {
        ops.push(json!({"type":"TimelineTerminateTimeline","direction":"Bottom"}));
    }
    payload(ops)
}

fn parsed(value: Value) -> Page {
    parse_page(&value.to_string()).unwrap()
}

fn request(scope: FetchScope) -> FetchRequest {
    FetchRequest {
        handle: "Target".into(),
        scope,
    }
}

fn range() -> FetchScope {
    let at = |second| {
        chrono::DateTime::parse_from_rfc3339(&format!("2026-12-29T10:00:{second:02}Z"))
            .unwrap()
            .timestamp_millis()
    };
    FetchScope::TimeRange {
        from_ms: at(10),
        to_ms: at(20),
    }
}

fn ids(result: &FetchResult) -> Vec<&str> {
    result.posts.iter().map(|post| post.id.as_str()).collect()
}

#[test]
fn filter_first_and_stop_at_the_first_strictly_older_target_post() {
    let mut quote = post("102", "TARGET", 20);
    quote["legacy"]["is_quote_status"] = json!(true);
    quote["quoted_status_result"]["result"] = post("901", "Other", 1);
    let mut reply = post("903", "Target", 1);
    reply["legacy"]["in_reply_to_status_id_str"] = json!("1");
    let mut retweet = post("904", "Target", 1);
    retweet["legacy"]["retweeted_status_result"] = json!({"result":{}});
    let mut article = post("905", "Target", 1);
    article["article"] = json!({});
    let mut ad = item(post("906", "Target", 1));
    ad["promotedMetadata"] = json!({});
    let pin = json!({"type":"TimelinePinEntry","entry":entry(post("101", "Target", 1))});
    let req = request(range());
    let mut scan = Scan::default();
    for (n, entries) in [
        vec![
            entry(post("100", "Target", 25)),
            entry(reply),
            entry(retweet),
            entry(article),
            entry(post("907", "Other", 1)),
            json!({"content":{"itemContent":ad}}),
        ],
        vec![
            json!({"content":{"items":[{"item":{"itemContent":item(quote)}}]}}),
            entry(post("103", "Target", 10)),
        ],
        vec![
            entry(post("103", "Target", 10)),
            entry(post("101", "Target", 10)),
        ],
        vec![
            entry(post("104", "Target", 9)),
            entry(post("105", "Target", 15)),
        ],
    ]
    .into_iter()
    .enumerate()
    {
        let page = parsed(payload(vec![
            pin.clone(),
            json!({"type":"TimelineAddEntries","entries":entries}),
        ]));
        assert_eq!(scan.accept(page, &req, n + 1), n == 3);
    }
    let result = scan.finish(None).unwrap();
    assert_eq!(ids(&result), ["102", "103", "101"]);
    assert_eq!(result.posts[0].quote.as_ref().unwrap().id, "901");
    assert!(result.warning.is_none());
    let mut empty = Scan::default();
    assert!(empty.accept(parsed(page(vec![post("106", "Target", 9)], false)), &req, 1));
    assert!(empty.finish(None).unwrap().posts.is_empty());
}

#[test]
fn count_distinguishes_sufficient_data_natural_end_and_missing_pages() {
    let req = request(FetchScope::Count(3));
    let first = page(vec![post("101", "Target", 23)], false);
    let top_only = payload(vec![
        json!({"type":"TimelineTerminateTimeline","direction":"Top"}),
        json!({"type":"TimelineAddEntries","entries":[]}),
    ]);
    for exhausted in [false, true] {
        let mut scan = Scan::default();
        assert!(!scan.accept(parsed(first.clone()), &req, 1));
        assert!(!scan.accept(parsed(top_only.clone()), &req, 2));
        let mut posts = vec![post("101", "Target", 23), post("102", "Target", 22)];
        if !exhausted {
            posts.extend([post("103", "Target", 21), post("104", "Target", 20)]);
        }
        assert!(scan.accept(parsed(page(posts, exhausted)), &req, 3));
        assert_eq!(
            scan.finish(None).unwrap().posts.len(),
            if exhausted { 2 } else { 3 }
        );
    }
    for unknown in ["{", "{}", r#"{"errors":[{"message":"secret"}]}"#] {
        assert!(!parse_page(unknown)
            .err()
            .unwrap()
            .to_string()
            .contains("secret"));
    }
    assert!(!parsed(payload(vec![json!({"type":"TimelinePinEntry"})])).end);
    assert!(matches_timeline(
        "https://x.com/i/api/graphql/arbitrary/UserOriginalsTimeline?opaque=1"
    ));
    assert!(!matches_timeline(
        "https://x.com/i/api/graphql/arbitrary/UserTweets?UserOriginalsTimeline=1"
    ));
    assert!(!matches_timeline("http://x.com/UserOriginalsTimeline"));
    assert!(!matches_timeline(
        "https://other.example/UserOriginalsTimeline"
    ));
}

#[test]
fn visible_quotes_text_metrics_and_media_map_without_inventing_unknown_values() {
    let mut inner = post("702", "Other", 1);
    inner["core"]["user_results"]["result"] =
        json!({"legacy":{"screen_name":"Other","name":"引用者"}});
    inner["legacy"]["full_text"] = json!("");
    inner["legacy"]["in_reply_to_screen_name"] = json!("third");
    inner["legacy"]["in_reply_to_status_id_str"] = json!("703");
    let mut outer = post("9007199254740993", "Target", 20);
    outer["note_tweet"]["note_tweet_results"]["result"]["text"] = json!("展开正文\n第二行");
    outer["quoted_status_result"]["result"] = inner;
    let legacy = &mut outer["legacy"];
    for (key, value) in [
        ("favorite_count", json!(0)),
        ("bookmark_count", json!("2")),
        ("reply_count", json!(3)),
        ("retweet_count", json!(4)),
        ("quote_count", json!(5)),
    ] {
        legacy[key] = value;
    }
    legacy["extended_entities"]["media"] = json!([
        {"type":"photo","media_url_https":"https://pbs.twimg.com/media/PHOTO","original_info":{"width":100,"height":200}},
        {"type":"video","media_url_https":"https://pbs.twimg.com/ext_tw_video_thumb/V","video_info":{"duration_millis":1500,"variants":[
            {"content_type":"video/mp4","bitrate":600,"url":"https://elsewhere.example/v.mp4"},
            {"content_type":"video/mp4","bitrate":100,"url":"https://video.twimg.com/low.mp4"},
            {"content_type":"application/x-mpegURL","bitrate":500,"url":"https://video.twimg.com/stream.m3u8"},
            {"content_type":"video/mp4","bitrate":200,"url":"https://video.twimg.com/best.mp4"}]}},
        {"type":"animated_gif","media_url_https":"https://pbs.twimg.com/tweet_video_thumb/G","video_info":{"variants":[]}}
    ]);
    outer["views"]["count"] = json!("6");
    let wrapped = json!({"__typename":"TweetWithVisibilityResults","tweet":outer});
    let result = target_post(&wrapped, "target").unwrap().unwrap();
    assert_eq!(result.url, "https://x.com/Target/status/9007199254740993");
    assert_eq!(result.text, "展开正文\n第二行");
    assert_eq!(
        result.metrics,
        PostMetrics {
            views: Some(6),
            likes: Some(0),
            bookmarks: Some(2),
            replies: Some(3),
            reposts: Some(4),
            quotes: Some(5)
        }
    );
    let quote = result.quote.unwrap();
    assert_eq!(quote.text, "");
    assert_eq!(quote.author.name, "引用者");
    assert_eq!(quote.metrics, PostMetrics::default());
    assert_eq!(
        quote.replying_to.unwrap().url.as_deref(),
        Some("https://x.com/third/status/703")
    );
    assert!(quote.quote.is_none());
    assert_eq!(result.media[0].width, Some(100));
    assert_eq!(result.media[0].height, Some(200));
    assert_eq!(
        result.media[1].url.as_deref(),
        Some("https://video.twimg.com/best.mp4")
    );
    assert_eq!(result.media[1].duration, Some(1.5));
    assert!(result.media[2].url.is_none() && result.media[2].thumbnail_url.is_some());
}

#[test]
fn ignores_missing_complete_and_broken_deeper_quotes_without_warning() {
    let rows = [
        ("101", None),
        ("102", Some(post("301", "Third", 1))),
        (
            "103",
            Some(json!({"__typename":"Tweet","legacy":{"created_at":"bad"}})),
        ),
    ]
    .map(|(id, nested)| {
        let mut direct = post("201", "Other", 2);
        direct["legacy"]["is_quote_status"] = json!(true);
        if let Some(nested) = nested {
            direct["quoted_status_result"]["result"] = nested;
        }
        let mut root = post(id, "Target", 15);
        root["legacy"]["is_quote_status"] = json!(true);
        root["quoted_status_result"]["result"] = direct;
        root
    });
    let mut unavailable = post("104", "Target", 15);
    unavailable["legacy"]["is_quote_status"] = json!(true);
    unavailable["quoted_status_result"]["result"] = json!({"__typename":"TweetTombstone"});
    let mut scan = Scan::default();
    assert!(scan.accept(
        parsed(page(rows.into_iter().chain([unavailable]).collect(), true)),
        &request(range()),
        1
    ));
    let result = scan.finish(None).unwrap();
    assert_eq!(ids(&result), ["101", "102", "103", "104"]);
    assert!(result.warning.is_none());
    for post in &result.posts[..3] {
        let quote = post.quote.as_ref().unwrap();
        assert_eq!(quote.id, "201");
        assert!(quote.quote.is_none());
    }
    assert!(result.posts[3].quote.is_none());
}

#[test]
fn missing_empty_or_broken_quotes_do_not_fail_the_authors_post() {
    let mut quote_missing = post("101", "Target", 15);
    quote_missing["legacy"]["is_quote_status"] = json!(true);
    let mut quote_broken = quote_missing.clone();
    quote_broken["quoted_status_result"]["result"] = post("201", "Other", 2);
    quote_broken["quoted_status_result"]["result"]["legacy"]["created_at"] = json!("bad");
    let mut quote_empty = quote_missing.clone();
    quote_empty["legacy"]["quoted_status_id_str"] = json!("201");
    quote_empty["quoted_status_result"] = json!({});
    for root in [quote_missing, quote_empty, quote_broken] {
        let mut scan = Scan::default();
        scan.accept(parsed(page(vec![root], true)), &request(range()), 1);
        let result = scan.finish(None).unwrap();
        assert_eq!(ids(&result), ["101"]);
        assert!(result.posts[0].quote.is_none());
        assert!(result.warning.is_none());
    }
}

#[test]
fn incomplete_items_are_not_upsertable_and_never_make_an_empty_success() {
    let mut missing_name = post("102", "Target", 15);
    missing_name["core"]["user_results"]["result"]["core"]["name"] = Value::Null;
    let req = request(range());
    for valid in [false, true] {
        let mut scan = Scan::default();
        let mut posts = vec![
            missing_name.clone(),
            post("0", "Target", 15),
            json!({"__typename":"TweetUnavailable"}),
        ];
        if valid {
            posts.push(post("107", "Target", 19));
        }
        posts.push(post("105", "Target", 9));
        assert!(scan.accept(parsed(page(posts, false)), &req, 1));
        let result = scan.finish(None);
        if valid {
            let result = result.unwrap();
            assert_eq!(ids(&result), ["107"]);
            assert!(result.warning.is_some());
        } else {
            assert!(result.is_err());
        }
    }
}

const TEST_API: &str = "https://x.com/i/api/graphql/synthetic/UserOriginalsTimeline?opaque=1";

#[derive(Default, Debug)]
pub(crate) struct BrowserCalls {
    pub(crate) bodies: usize,
    pub(crate) details: Vec<String>,
    pub(crate) scrolls: usize,
    pub(crate) closed: bool,
    opened_at: Option<Instant>,
    close_idle: Duration,
}

pub(crate) enum Scenario {
    Pages(Vec<Value>),
    StallBody(Value, mpsc::Sender<()>),
    NoTimeline,
    Blocked,
    Closed,
}

pub(crate) fn serve(handle: &str, scenario: Scenario) -> (Settings, JoinHandle<BrowserCalls>) {
    serve_at(handle, scenario, None)
}

pub(crate) fn serve_local(
    handle: &str,
    scenario: Scenario,
    port_file: &std::path::Path,
) -> (Settings, JoinHandle<BrowserCalls>) {
    serve_at(handle, scenario, Some(port_file))
}

fn serve_at(
    handle: &str,
    scenario: Scenario,
    port_file: Option<&std::path::Path>,
) -> (Settings, JoinHandle<BrowserCalls>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let local = port_file.is_some();
    let settings = if let Some(port_file) = port_file {
        std::fs::write(
            port_file,
            format!("{}\n/devtools/browser/abcd-ef\n", addr.port()),
        )
        .unwrap();
        Settings {
            active: Browser::Local,
            local_url: format!("http://{addr}"),
            docker_url: "http://127.0.0.1:1".into(),
        }
    } else {
        Settings {
            active: Browser::Docker,
            local_url: "http://127.0.0.1:1".into(),
            docker_url: format!("http://{addr}"),
        }
    };
    let handle = handle.to_owned();
    let server = thread::spawn(move || {
        let (mut http, _) = listener.accept().unwrap();
        let mut lines = BufReader::new(&http).lines();
        assert!(lines
            .next()
            .unwrap()
            .unwrap()
            .starts_with("GET /json/version "));
        for line in lines {
            if line.unwrap().is_empty() {
                break;
            }
        }
        if local {
            write!(
                http,
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
        } else {
            let meta = json!({"Browser":"Chrome/156","Protocol-Version":"1.3","webSocketDebuggerUrl":"ws://localhost:9222/devtools/browser/mock"});
            write!(http, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{meta}").unwrap();
        }
        drop(http);
        let (socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(8)))
            .unwrap();
        serve_socket(accept(socket).unwrap(), &handle, scenario)
    });
    (settings, server)
}

fn serve_socket<S: std::io::Read + std::io::Write>(
    mut ws: tokio_tungstenite::tungstenite::WebSocket<S>,
    handle: &str,
    scenario: Scenario,
) -> BrowserCalls {
    let mut calls = BrowserCalls::default();
    let mut enabled = false;
    let next = |ws: &mut tokio_tungstenite::tungstenite::WebSocket<S>, id: usize, api: &str| {
        for (session, rid) in [
            ("unrelated-session", format!("foreign-{id}")),
            ("own-session", id.to_string()),
        ] {
            for (method, params) in [
                (
                    "Network.requestWillBeSent",
                    json!({"requestId":rid,"request":{"url":api}}),
                ),
                (
                    "Network.responseReceived",
                    json!({"requestId":rid,"response":{"url":api,"status":200}}),
                ),
                ("Network.loadingFinished", json!({"requestId":rid})),
            ] {
                ws.send(Message::text(
                    json!({"sessionId":session,"method":method,"params":params}).to_string(),
                ))
                .unwrap();
            }
        }
    };
    let mut url = format!("https://x.com/{handle}");
    let mut attached = false;
    let mut last_command = Instant::now();
    loop {
        let msg: Value = serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
        let params = &msg["params"];
        let value = match msg["method"].as_str().unwrap() {
            "Target.createTarget" => {
                assert!(calls.opened_at.is_none());
                calls.opened_at = Some(Instant::now());
                assert_eq!(
                    *params,
                    json!({"url":"about:blank","newWindow":true,"width":1080,"height":900})
                );
                json!({"targetId":"owned"})
            }
            "Target.attachToTarget" => {
                assert!(!attached);
                attached = true;
                assert_eq!(params["targetId"], "owned");
                json!({"sessionId":"own-session"})
            }
            "Network.enable" => {
                enabled = true;
                json!({})
            }
            "Page.navigate"
                if params["url"]
                    .as_str()
                    .unwrap()
                    .starts_with("https://x.com/i/status/") =>
            {
                assert!(attached && enabled);
                url = params["url"].as_str().unwrap().to_owned();
                let id = url.rsplit('/').next().unwrap();
                assert!(!calls.details.iter().any(|seen| seen == id));
                calls.details.push(id.to_owned());
                let api=format!("https://x.com/i/api/graphql/key/TweetDetail?variables=%7B%22focalTweetId%22%3A%22{id}%22%7D");
                next(&mut ws, 1000, &api);
                json!({"frameId":"frame","loaderId":"loader"})
            }
            "Page.navigate" => {
                assert!(enabled);
                assert_eq!(params["url"], url);
                if matches!(scenario, Scenario::Pages(_) | Scenario::StallBody(_, _)) {
                    next(&mut ws, 0, TEST_API);
                }
                if matches!(scenario, Scenario::StallBody(_, _)) {
                    next(&mut ws, 1, TEST_API);
                }
                json!({"frameId":"frame","loaderId":"loader"})
            }
            "Page.getFrameTree" => json!({"frameTree":{"frame":{"url":url,"loaderId":"loader"}}}),
            "Page.createIsolatedWorld" => json!({"executionContextId":3}),
            "Runtime.evaluate" => {
                assert_eq!(msg["sessionId"], "own-session");
                if params["expression"]
                    .as_str()
                    .unwrap()
                    .starts_with("window.scrollBy")
                {
                    calls.scrolls += 1;
                    assert_eq!(calls.bodies, calls.scrolls);
                    next(&mut ws, calls.scrolls, TEST_API);
                    json!({"result":{}})
                } else if matches!(scenario, Scenario::Closed) {
                    ws.send(Message::text(
                        json!({"id":msg["id"],"error":{"message":"internal URL"}}).to_string(),
                    ))
                    .unwrap();
                    continue;
                } else {
                    json!({"result":{"value":{"origin":"https://x.com","path":format!("/{handle}"),"visible":true,"blocked":matches!(scenario, Scenario::Blocked)}}})
                }
            }
            "Network.getResponseBody" if params["requestId"] == "1000" => {
                let id = calls.details.last().unwrap();
                let body = json!({"data":{"threaded_conversation_with_injections_v2":{"instructions":[{"type":"TimelineAddEntries","entries":[{"content":{"itemContent":{"itemType":"TimelineTweet","tweet_results":{"result":{"rest_id":id}}}}}]},{"type":"TimelineTerminateTimeline","direction":"Bottom"}]}}});
                json!({"base64Encoded":false,"body":body.to_string()})
            }
            "Network.getResponseBody" => {
                let i = calls.bodies;
                assert_eq!(
                    params["requestId"],
                    i.to_string(),
                    "only the owned session, in order"
                );
                calls.bodies += 1;
                let value = match &scenario {
                    Scenario::Pages(pages) => &pages[i],
                    Scenario::StallBody(first, _) if i == 0 => first,
                    Scenario::StallBody(_, signal) => {
                        let _ = signal.send(());
                        continue;
                    }
                    _ => panic!("unexpected response body"),
                };
                json!({"base64Encoded":true,"body":STANDARD.encode(value.to_string())})
            }
            "Page.captureScreenshot" => {
                assert_eq!(msg["sessionId"], "own-session");
                assert_eq!(params["format"], "jpeg");
                if matches!(scenario, Scenario::Closed) {
                    json!({})
                } else {
                    json!({"data":STANDARD.encode([0xff,0xd8,0xff])})
                }
            }
            "Target.closeTarget" => {
                assert_eq!(params["targetId"], "owned");
                assert!(msg.get("sessionId").is_none());
                calls.close_idle = last_command.elapsed();
                calls.closed = true;
                json!({"success":true})
            }
            method => panic!("unexpected browser command {method}"),
        };
        last_command = Instant::now();
        ws.send(Message::text(
            json!({"id":msg["id"],"result":value}).to_string(),
        ))
        .unwrap();
        if calls.closed {
            let _ = ws.read();
            return calls;
        }
    }
}

#[tokio::test]
async fn batch_reuses_one_target_for_author_and_two_threads() -> ImportResult<()> {
    let (settings, server) = serve(
        "Target",
        Scenario::Pages(vec![page(
            vec![post("101", "Target", 20), post("102", "Target", 10)],
            true,
        )]),
    );
    let mut window = BatchWindow::default();
    let request = FetchRequest {
        handle: "Target".into(),
        scope: FetchScope::Count(2),
    };
    let posts = window
        .author(&settings, None, request, &mut None)
        .await?
        .posts;
    assert_eq!(posts.len(), 2);
    for post in posts {
        let start = Instant::now();
        let mut received = Vec::new();
        assert!(window
            .replies(
                &settings,
                None,
                crate::platforms::x::replies::Query {
                    id: &post.id,
                    previous: None,
                    latest_ms: None,
                },
                std::future::pending(),
                |page| {
                    received.extend_from_slice(page);
                    Ok(())
                },
            )
            .await?
            .is_some());
        assert!(received.is_empty());
        assert!(start.elapsed() >= Duration::from_secs(2));
    }
    window.close().await;
    let calls = server.join().unwrap();
    assert!(calls.closed);
    assert_eq!(calls.details.len(), 2);
    Ok(())
}

#[tokio::test]
async fn browser_scrolls_waits_and_closes_only_the_new_window() {
    let pages = vec![
        page(vec![post("101", "Target", 20)], false),
        page(vec![post("102", "Target", 9)], false),
    ];
    let (settings, server) = serve("Target", Scenario::Pages(pages));
    let previous_window = AtomicBool::new(false);
    assert!(fetch_author(
        &settings,
        None,
        &previous_window,
        request(FetchScope::Count(0)),
        &JOBS,
        PAGE_LIMIT,
        &mut None
    )
    .await
    .unwrap()
    .posts
    .is_empty());
    let result = fetch_author(
        &settings,
        None,
        &previous_window,
        request(range()),
        &JOBS,
        PAGE_LIMIT,
        &mut None,
    )
    .await
    .unwrap();
    assert_eq!(ids(&result), ["101"]);
    assert!(result.warning.is_none());
    let calls = server.join().unwrap();
    assert_eq!((calls.bodies, calls.scrolls, calls.closed), (2, 1, true));
    assert!(calls.close_idle >= Duration::from_secs(2));

    let (settings, server) = serve("Next", Scenario::Pages(vec![page(vec![], true)]));

    let mut next = request(range());
    next.handle = "Next".into();
    let start = Instant::now();
    fetch_author(
        &settings,
        None,
        &previous_window,
        next,
        &JOBS,
        PAGE_LIMIT,
        &mut None,
    )
    .await
    .unwrap();
    let calls = server.join().unwrap();
    assert!(calls.opened_at.unwrap() - start >= Duration::from_secs(2));
    assert!(calls.close_idle >= Duration::from_secs(2));
}

#[test]
fn author_delays_are_whole_milliseconds_in_range() {
    for _ in 0..100 {
        let delay = author_delay();
        assert!((2000..=5000).contains(&delay.as_millis()));
        assert_eq!(delay.subsec_nanos() % 1_000_000, 0);
        let delay = post_author_delay();
        assert!((5000..=10000).contains(&delay.as_millis()));
        assert_eq!(delay.subsec_nanos() % 1_000_000, 0);
    }
}

#[tokio::test]
async fn first_page_timeout_captures_before_closing_without_losing_the_error() {
    let (settings, server) = serve("Target", Scenario::NoTimeline);
    let mut image = None;
    let error = fetch_author(
        &settings,
        None,
        &AtomicBool::new(false),
        request(range()),
        &Jobs::default(),
        Duration::from_secs(2),
        &mut image,
    )
    .await
    .unwrap_err();
    assert_eq!(error.to_string(), "XBrowser 第 1 页等待超时");
    assert_eq!(image, Some(vec![0xff, 0xd8, 0xff]));
    assert!(server.join().unwrap().closed);
}

#[tokio::test]
async fn timeout_or_exit_keeps_first_body_and_closes_the_owned_window() {
    for exit in [false, true] {
        let (send, receive) = mpsc::channel();
        let (settings, server) = serve(
            "Target",
            Scenario::StallBody(page(vec![post("101", "Target", 20)], false), send),
        );
        let jobs = Arc::new(Jobs::default());
        let shutdown = exit.then(|| {
            let jobs = Arc::clone(&jobs);
            thread::spawn(move || {
                receive.recv_timeout(Duration::from_secs(6)).unwrap();
                assert!(jobs.shutdown(Duration::from_secs(4)));
            })
        });
        let previous_window = AtomicBool::new(false);
        let mut image = None;
        let result = fetch_author(
            &settings,
            None,
            &previous_window,
            request(range()),
            &jobs,
            Duration::from_secs(2),
            &mut image,
        )
        .await
        .unwrap();
        assert_eq!(image, (!exit).then_some(vec![0xff, 0xd8, 0xff]));
        assert_eq!(ids(&result), ["101"]);
        assert!(result.warning.unwrap().contains(if exit {
            "退出"
        } else {
            "第 2 页等待超时"
        }));
        let calls = server.join().unwrap();
        assert_eq!((calls.bodies, calls.scrolls, calls.closed), (2, 0, true));
        if let Some(shutdown) = shutdown {
            shutdown.join().unwrap();
            assert!(fetch_author(
                &settings,
                None,
                &previous_window,
                request(range()),
                &jobs,
                PAGE_LIMIT,
                &mut None
            )
            .await
            .unwrap_err()
            .to_string()
            .contains("退出"));
        }
    }
}

#[tokio::test]
async fn login_or_closed_page_cannot_look_like_empty_success() {
    for (scenario, expected) in [
        (Scenario::Blocked, "登录"),
        (Scenario::Closed, "页面是否关闭"),
    ] {
        let (settings, server) = serve("Target", scenario);
        let error = fetch_author(
            &settings,
            None,
            &AtomicBool::new(false),
            request(range()),
            &JOBS,
            PAGE_LIMIT,
            &mut None,
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(error.contains(expected));
        assert!(!error.contains("internal URL"));
        let calls = server.join().unwrap();
        assert_eq!((calls.bodies, calls.scrolls, calls.closed), (0, 0, true));
    }
}
