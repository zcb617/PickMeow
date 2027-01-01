use super::{ApiServerHandle, ApiServiceConfig, ApiServiceRuntime, Listener, TcpListener};
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::{header, Client, RequestBuilder};
use serde_json::{json, Value};
use social_service::services::{api_config, archive::seed_api_fixture};
use tempfile::TempDir;

mod x_read;

const BILI_SINGLE: &str = "BV0000000001";
const BILI_MULTI: &str = "BV0000000002";
const BILI_PLACEHOLDER: &str = "BV0000000003";
const BILI_TEXT: &str = "稀有逐字稿短语\n 原样保留 ÄÖ！";
fn seed_bilibili(s: &TestServer) -> rusqlite::Connection {
    let db = rusqlite::Connection::open(s._dir.path().join("library.sqlite")).unwrap();
    for (bv, count, title, date) in [
        (BILI_SINGLE, 1, "已采单视频", "2026-05-02"),
        (BILI_MULTI, 3, "已采选集", "2026-05-01"),
        (BILI_PLACEHOLDER, 2, "仅占位关键词", "2026-05-03"),
    ] {
        db.execute("INSERT INTO bilibili_videos(bvid,channel_id,channel_name,title,published_date,source_url,duration_ms,part_count) VALUES(?1,'123','合成UP主',?2,?3,?4,9000,?5)", rusqlite::params![bv,title,date,format!("https://www.bilibili.com/video/{bv}"),count]).unwrap();
        for part in 1..=count {
            let collected = bv == BILI_SINGLE || bv == BILI_MULTI && part == 2;
            let id = if part == 1 {
                bv.to_owned()
            } else {
                format!("{bv}_p{part}")
            };
            db.execute("INSERT INTO bilibili_video_parts(bvid,part,video_id,part_title,source_url,duration_ms,transcript,language,segments,collected_ms) VALUES(?1,?2,?3,?4,?5,1000,?6,?7,?8,?9)", rusqlite::params![bv,part,id,format!("分集{part}"),format!("https://www.bilibili.com/video/{bv}?p={part}"),collected.then_some(BILI_TEXT),collected.then_some("zh"),collected.then_some(r#"[{"start_ms":123,"end_ms":null,"text":"原文","append":true,"offsets":[{"offset_ms":4,"text":"原"}]}]"#),collected.then_some(3000)]).unwrap();
        }
    }
    db.execute("INSERT INTO bilibili_metrics(bvid,observed_ms,views,likes,comments) VALUES(?1,4000,9223372036854775807,0,NULL)", [BILI_SINGLE]).unwrap();
    db.execute("INSERT INTO bilibili_metrics(bvid,observed_ms,views,likes,comments) VALUES(?1,4000,17,9,3)", [BILI_MULTI]).unwrap();
    db
}
fn tool_args(name: &str, arguments: Value) -> Value {
    json!({"name":name,"arguments":arguments})
}
fn tool_json(result: Value) -> Value {
    assert_eq!(result["isError"], false, "{result}");
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[tokio::test]
async fn bilibili_rest_and_mcp_read_same_collected_single_and_multi_parts() {
    let s = TestServer::new().await;
    let _db = seed_bilibili(&s);
    let page = s.get("bilibili/videos", 200).await;
    assert_eq!(
        page,
        tool_json(
            s.rpc("tools/call", tool_args("list_bilibili_videos", json!({})))
                .await
        )
    );
    assert!(page["limit"].is_null());
    assert_eq!(page["offset"], 0);
    assert_eq!(page["items"].as_array().unwrap().len(), 2);
    let first = &page["items"][0];
    assert_eq!(
        first,
        &json!({"videoId":BILI_SINGLE,"bvid":BILI_SINGLE,"part":1,"partTitle":"分集1","title":"已采单视频","channelId":"123","channelName":"合成UP主","publishedDate":"2026-05-02","sourceUrl":format!("https://www.bilibili.com/video/{BILI_SINGLE}?p=1"),"durationMs":1000,"collectedMs":3000,"views":i64::MAX.to_string(),"likes":"0","comments":null})
    );
    let second = &page["items"][1];
    assert_eq!(second["videoId"], format!("{BILI_MULTI}_p2"));
    assert_eq!(second["part"], 2);
    assert_eq!(second["views"], "17");
    assert_eq!(second["likes"], "9");
    assert_eq!(second["comments"], "3");
    for summary in page["items"].as_array().unwrap() {
        assert!(summary.get("transcript").is_none());
        let id = summary["videoId"].as_str().unwrap();
        let rest = s.get(&format!("bilibili/videos/{id}"), 200).await;
        assert_eq!(
            rest,
            tool_json(
                s.rpc(
                    "tools/call",
                    tool_args("get_bilibili_video", json!({"id":id}))
                )
                .await
            )
        );
        assert_eq!(&rest["summary"], summary);
        assert_eq!(
            rest["transcript"],
            json!({"text":BILI_TEXT,"language":"zh","segments":[{"startMs":123,"endMs":null,"text":"原文","append":true,"offsets":[{"offsetMs":4,"text":"原"}]}]})
        );
    }
    for (query, args, expected) in [
        (
            "?keyword=稀有逐字稿短语",
            json!({"keyword":"稀有逐字稿短语"}),
            2,
        ),
        (
            "?channelId=123&fromDate=2026-05-02&toDate=2026-05-02",
            json!({"channelId":"123","fromDate":"2026-05-02","toDate":"2026-05-02"}),
            1,
        ),
        ("?channelId=456", json!({"channelId":"456"}), 0),
        ("?keyword=分集2", json!({"keyword":"分集2"}), 1),
        (
            "?limit=1&offset=1&sort=views",
            json!({"limit":1,"offset":1,"sort":"views"}),
            1,
        ),
        ("?sort=likes", json!({"sort":"likes"}), 2),
        ("?sort=comments", json!({"sort":"comments"}), 2),
    ] {
        let rest = s.get(&format!("bilibili/videos{query}"), 200).await;
        assert_eq!(
            rest,
            tool_json(
                s.rpc("tools/call", tool_args("list_bilibili_videos", args))
                    .await
            )
        );
        assert_eq!(rest["items"].as_array().unwrap().len(), expected);
    }
    s.listener.stop().await;
}

#[tokio::test]
async fn bilibili_ai_excludes_matching_placeholders_and_rejects_uncollected_or_missing_parts() {
    let s = TestServer::new().await;
    let db = seed_bilibili(&s);
    let rest = s.get("bilibili/videos?keyword=仅占位关键词", 200).await;
    assert_eq!(rest["items"], json!([]));
    assert_eq!(
        rest,
        tool_json(
            s.rpc(
                "tools/call",
                tool_args("list_bilibili_videos", json!({"keyword":"仅占位关键词"}))
            )
            .await
        )
    );
    for id in [
        BILI_PLACEHOLDER.to_owned(),
        format!("{BILI_PLACEHOLDER}_p2"),
        BILI_MULTI.to_owned(),
        format!("{BILI_MULTI}_p3"),
        "missing".into(),
    ] {
        assert!(s.get(&format!("bilibili/videos/{id}"), 404).await.is_null());
        let response = s
            .rpc(
                "tools/call",
                tool_args("get_bilibili_video", json!({"id":id})),
            )
            .await;
        assert_eq!(response["isError"], true);
        assert!(response.to_string().contains("未找到已归档的 B 站逐字稿"));
        assert!(!response.to_string().contains("library.sqlite"));
    }
    for (query, args) in [
        ("?favoritesOnly=true", json!({"favoritesOnly":true})),
        ("?unknown=true", json!({"unknown":true})),
        ("?limit=0", json!({"limit":0})),
        ("?offset=-1", json!({"offset":-1})),
        ("?sort=bookmarks", json!({"sort":"bookmarks"})),
        ("?fromMs=1", json!({"fromMs":1})),
    ] {
        s.get(&format!("bilibili/videos{query}"), 400).await;
        assert_eq!(
            s.rpc("tools/call", tool_args("list_bilibili_videos", args))
                .await["isError"],
            true
        );
    }
    for args in [
        json!({"id":7}),
        json!({"bvid":BILI_SINGLE}),
        json!({"id":BILI_SINGLE,"extra":true}),
    ] {
        assert_eq!(
            s.rpc("tools/call", tool_args("get_bilibili_video", args))
                .await["isError"],
            true
        );
    }
    for tool in [
        "sync_bilibili_metrics",
        "set_bilibili_favorite",
        "collect_bilibili",
        "get_bilibili_cover",
    ] {
        assert_eq!(
            s.rpc("tools/call", tool_args(tool, json!({"id":BILI_SINGLE})))
                .await["isError"],
            true
        );
    }
    for table in [
        "bilibili_tasks",
        "bilibili_attempts",
        "bilibili_channel_sync",
        "youtube_tasks",
    ] {
        assert_eq!(
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM bilibili_video_parts WHERE collected_ms IS NOT NULL",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        2
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM bilibili_metrics", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        2
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM bilibili_videos WHERE favorite_ms IS NOT NULL",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    s.listener.stop().await;
}

#[tokio::test]
async fn bilibili_read_routes_inherit_auth_and_offer_no_write_routes() {
    let s = TestServer::new().await;
    for path in [
        "/api/v1/bilibili/videos",
        "/api/v1/bilibili/videos/BV0000000001",
    ] {
        check(s.client.get(s.url(path)), 401).await;
        check(s.client.get(s.url(path)).bearer_auth("incorrect"), 401).await;
        for method in [
            reqwest::Method::POST,
            reqwest::Method::PUT,
            reqwest::Method::DELETE,
        ] {
            check(
                s.client.request(method, s.url(path)).bearer_auth(TOKEN),
                405,
            )
            .await;
        }
    }
    s.listener.stop().await;
}

const TOKEN: &str = "fixture-only-12345678";
struct TestServer {
    _dir: TempDir,
    listener: Listener,
    client: Client,
}
impl TestServer {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        seed_api_fixture(dir.path()).unwrap();
        let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let listener = Listener::start(
            socket,
            dir.path().to_owned(),
            &ApiServiceConfig {
                token: TOKEN.into(),
                ..Default::default()
            },
        );
        Self {
            _dir: dir,
            listener,
            client: Client::builder().no_proxy().build().unwrap(),
        }
    }
    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.listener.addr)
    }
    async fn get(&self, path: &str, status: u16) -> Value {
        check(
            self.client
                .get(self.url(&format!("/api/v1/{path}")))
                .bearer_auth(TOKEN),
            status,
        )
        .await["data"]
            .take()
    }
    async fn post(&self, path: &str, value: Value, status: u16) -> Value {
        check(
            self.client
                .post(self.url(path))
                .bearer_auth(TOKEN)
                .json(&value),
            status,
        )
        .await["data"]
            .take()
    }
    async fn rpc(&self, method: &str, params: Value) -> Value {
        let request = json!({"jsonrpc":"2.0","id":"r","method":method,"params":params});
        let response = self
            .client
            .post(self.url("/mcp"))
            .bearer_auth(TOKEN)
            .json(&request)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let v = response.json::<Value>().await.unwrap();
        assert_eq!(v["id"], "r");
        assert_eq!(v["jsonrpc"], "2.0");
        v["result"].clone()
    }
}
async fn check(request: RequestBuilder, status: u16) -> Value {
    let response = request.send().await.unwrap();
    assert_eq!(response.status(), status);
    let text = response.text().await.unwrap();
    for forbidden in [
        "secret",
        "/private",
        TOKEN,
        "旧正文",
        "旧标题",
        "archiveRoot",
        "relativeDir",
        "SELECT ",
    ] {
        assert!(!text.contains(forbidden), "{text}")
    }
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["code"], status);
    assert_eq!(v.get("extendData"), Some(&Value::Null));
    if status != 200 {
        assert_eq!(v["data"], Value::Null)
    }
    v
}
#[tokio::test]
async fn auth_and_body_limit() {
    let s = TestServer::new().await;
    for path in [
        "/api/v1/articles",
        "/api/v1/articles/1/cover",
        "/api/v1/articles/1/images/1",
        "/api/v1/articles/1/videos/4",
        "/api/v1/authors",
        "/api/v1/unknown",
        "/mcp",
    ] {
        let a = check(s.client.get(s.url(path)), 401).await;
        let b = check(s.client.post(s.url(path)).bearer_auth("incorrect"), 401).await;
        assert_eq!(a, b);
        assert_eq!(a["message"], "未授权：访问令牌无效或缺失");
        check(
            s.client
                .post(s.url(path))
                .bearer_auth(TOKEN)
                .body(vec![0; 256 * 1024 + 1]),
            400,
        )
        .await;
    }
    s.listener.stop().await;
}
#[tokio::test]
async fn mcp_youtube_search_pages_local_transcripts_and_reads_original_text() {
    let s = TestServer::new().await;
    let db = rusqlite::Connection::open(s._dir.path().join("library.sqlite")).unwrap();
    let text = "稀有短语\n未改写的最后一行。";
    for (id, published_date, transcript) in [
        ("Example_V01", "2026-05-02", text),
        ("Example_V02", "2026-05-01", "稀有短语"),
    ] {
        db.execute(
            "INSERT INTO youtube_videos (video_id,channel_id,channel_name,title,published_date,source_url,transcript,language,segments)
             VALUES(?1,'UC0000000000000000000000','示例频道','测试标题',?2,?3,?4,'zh',?5)",
            rusqlite::params![id, published_date, format!("https://www.youtube.com/watch?v={id}"), transcript,
                r#"[{"start_ms":0,"end_ms":1000,"text":"稀有短语","append":false,"offsets":[{"offset_ms":0,"text":"稀有"}]}]"#],
        ).unwrap();
    }
    let params = |name, args| json!({"name":name,"arguments":args});
    let decoded = |result: Value| {
        assert_eq!(result["isError"], false, "{result}");
        serde_json::from_str::<Value>(result["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    let page = decoded(
        s.rpc(
            "tools/call",
            params("list_youtube_videos", json!({"keyword":"稀有短语"})),
        )
        .await,
    );
    assert!(page["limit"].is_null());
    assert_eq!(page["offset"], 0);
    assert_eq!(page["items"].as_array().unwrap().len(), 2);
    assert_eq!(page["items"][0]["id"], "Example_V01");
    assert_eq!(page["items"][0]["publishedDate"], "2026-05-02");
    assert!(page["items"][0].get("publishedMs").is_none());
    assert!(page["items"][0].get("transcript").is_none());
    let same_day = decoded(
        s.rpc(
            "tools/call",
            params(
                "list_youtube_videos",
                json!({"fromDate":"2026-05-02","toDate":"2026-05-02"}),
            ),
        )
        .await,
    );
    assert_eq!(same_day["items"], json!([page["items"][0]]));
    let next = decoded(
        s.rpc(
            "tools/call",
            params(
                "list_youtube_videos",
                json!({"keyword":"稀有短语","limit":1,"offset":1}),
            ),
        )
        .await,
    );
    assert_eq!(next["items"].as_array().unwrap().len(), 1);
    assert_eq!(next["items"][0]["id"], "Example_V02");
    let detail = decoded(
        s.rpc(
            "tools/call",
            params("get_youtube_video", json!({"id":"Example_V01"})),
        )
        .await,
    );
    assert_eq!(detail["summary"], page["items"][0]);
    assert_eq!(
        detail["transcript"],
        json!({"text":text,"language":"zh","segments":[
        {"startMs":0,"endMs":1000,"text":"稀有短语","append":false,"offsets":[{"offsetMs":0,"text":"稀有"}]}]})
    );
    db.execute_batch("WITH RECURSIVE ids(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM ids WHERE i<102)
        INSERT INTO youtube_videos (video_id,channel_id,channel_name,title,published_date,source_url,transcript,segments)
        SELECT printf('Page%07d',i),'UC0000000000000000000000','示例频道','分页验证','2026-05-01','https://example.org','分页正文','[]' FROM ids").unwrap();
    for (args, expected) in [
        (json!({"keyword":"分页验证"}), 102),
        (json!({"keyword":"分页验证","limit":101}), 101),
    ] {
        let result = decoded(
            s.rpc("tools/call", params("list_youtube_videos", args))
                .await,
        );
        assert_eq!(result["items"].as_array().unwrap().len(), expected);
    }
    for (name, args) in [
        ("list_youtube_videos", json!({"limit":0})),
        ("list_youtube_videos", json!({"fromMs":2,"toMs":1})),
        (
            "list_youtube_videos",
            json!({"fromDate":"2026-05-02T00:00:00Z"}),
        ),
        (
            "list_youtube_videos",
            json!({"fromDate":"2026-05-02","toDate":"2026-05-01"}),
        ),
        ("list_youtube_videos", json!({"unknown":true})),
        ("list_youtube_videos", json!({"favoritesOnly":true})),
        ("get_youtube_video", json!({"id":"absent"})),
        (
            "get_youtube_video",
            json!({"url":"https://www.youtube.com/watch?v=Example_V01"}),
        ),
        ("sync_youtube_metrics", json!({"id":"Example_V01"})),
        (
            "set_youtube_favorite",
            json!({"id":"Example_V01","enabled":true}),
        ),
        ("set_short_post_favorite", json!({"id":"7","enabled":true})),
    ] {
        let rejection = s.rpc("tools/call", params(name, args)).await;
        assert_eq!(rejection["isError"], true, "{rejection}");
        assert!(!rejection.to_string().contains("library.sqlite"));
    }
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM youtube_tasks", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    s.listener.stop().await;
}

#[tokio::test]
async fn filters_sort_and_pages() {
    let s = TestServer::new().await;
    let authors = s.get("authors", 200).await;
    assert_eq!(authors.as_array().unwrap().len(), 2);
    assert_eq!(
        authors[0],
        json!({"platform":"x","handle":"@Alice","author":"小明","following":true,"articleCount":2,"shortPostCount":0,"latestPublishedMs":3000,"latestPublished":"1970-01-01T00:00:03Z"})
    );
    assert_eq!(
        s.get("authors?onlyWithArticles=false", 200)
            .await
            .as_array()
            .unwrap()
            .len(),
        4
    );
    assert_eq!(
        s.get("authors?onlyWithArticles=false&q=jac", 200).await[0]["handle"],
        "@Jack"
    );
    let combined = concat!(
        "author=@Alice&title=rust&q=xm&from=1000&to=1000&state=full&favorite=true",
        "&minViews=11&minLikes=12&minBookmarks=13&minReplies=14&minReposts=15"
    );
    for (query, total) in [
        ("author=@aLIce", 2),
        ("author=alice", 2),
        ("author=小王", 2),
        ("author=alice,bob", 4),
        ("from=1000&to=1970-01-01T00:00:01Z", 1),
        ("from=1001", 2),
        ("to=999", 0),
        ("title=rUsT", 1),
        ("q=xiaoming%20新正文", 1),
        ("state=unverified", 1),
        ("favorite=false", 3),
        ("minLikes=13", 0),
        (combined, 1),
    ] {
        let v = s.get(&format!("articles?{query}"), 200).await;
        assert_eq!(v["total"], total, "{query}");
    }
    for (metric, name) in [
        ("views", "Views"),
        ("likes", "Likes"),
        ("bookmarks", "Bookmarks"),
        ("replies", "Replies"),
        ("reposts", "Reposts"),
    ] {
        assert_eq!(
            s.get(&format!("articles?min{name}=0"), 200).await["total"],
            2
        );
        for (order, ids) in [
            ("asc", ["2", "1", "4", "3"]),
            ("desc", ["1", "2", "4", "3"]),
        ] {
            let v = s
                .get(&format!("articles?sort={metric}&order={order}"), 200)
                .await;
            for (n, id) in ids.iter().enumerate() {
                assert_eq!(v["items"][n]["id"], *id);
            }
        }
    }
    for (order, ids) in [
        ("asc", ["1", "2", "4", "3"]),
        ("desc", ["4", "2", "1", "3"]),
    ] {
        let v = s
            .get(&format!("articles?sort=published&order={order}"), 200)
            .await;
        for (n, id) in ids.iter().enumerate() {
            assert_eq!(v["items"][n]["id"], *id);
        }
    }
    let page = s.get("articles?offset=2&limit=1", 200).await;
    assert_eq!(page["total"], 4);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["id"], "1");
    for k in ["body", "metrics", "views", "blocks"] {
        assert!(page["items"][0].get(k).is_none())
    }
    for q in [
        "limit=101",
        "limit=0",
        "offset=-1",
        "order=bad",
        "sort=bad",
        "state=bad",
        "from=invalid",
        "from=2&to=1",
    ] {
        s.get(&format!("articles?{q}"), 400).await;
    }
    s.listener.stop().await;
}
#[tokio::test]
async fn content_and_snapshots() {
    let s = TestServer::new().await;
    let expected_images = json!([
        {"kind":"cover","position":null,"available":true},
        {"kind":"block","position":1,"available":true},
        {"kind":"block","position":3,"available":false}
    ]);
    let expected_videos = json!([
        {"position":2,"available":false},
        {"position":4,"available":true}
    ]);
    let v = s.get("articles/1", 200).await;
    assert_eq!(v["collectedMs"], 20);
    assert_eq!(v["images"], expected_images);
    assert_eq!(v["videos"], expected_videos);
    let md = v["markdown"].as_str().unwrap();
    assert!(md.contains("- 封面图：可用（cover）"), "{md}");
    assert!(
        md.ends_with(
            "新正文\n\n[图片 position=1]\n\n[视频 position=2（未归档）]\n\n[图片 position=3（未归档）]\n\n[视频 position=4]"
        ),
        "{md}"
    );
    assert_eq!(v["blocks"], Value::Null);
    let v = s.get("articles/1?format=json", 200).await;
    assert_eq!(v["markdown"], Value::Null);
    assert_eq!(v["images"], expected_images);
    assert_eq!(v["videos"], expected_videos);
    assert_eq!(
        v["blocks"],
        json!([
            {"position":0,"kind":"text","text":"新正文"},
            {"position":1,"kind":"image","text":null,"available":true},
            {"position":2,"kind":"video","text":null,"available":false},
            {"position":3,"kind":"image","text":null,"available":false},
            {"position":4,"kind":"video","text":null,"available":true}
        ])
    );
    for (id, text) in [("2", "预览"), ("3", "回退正文")] {
        let item = s.get(&format!("articles/{id}"), 200).await;
        assert_eq!(item["images"], json!([]));
        assert_eq!(item["videos"], json!([]));
        assert!(item["markdown"].as_str().unwrap().ends_with(text));
    }
    for (path, mime, magic) in [
        (
            "/api/v1/articles/1/cover",
            "image/png",
            &b"\x89PNG\r\n\x1a\n"[..],
        ),
        (
            "/api/v1/articles/1/images/1",
            "image/jpeg",
            &b"\xff\xd8\xff"[..],
        ),
    ] {
        let resp = s
            .client
            .get(s.url(path))
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200, "{path}");
        assert_eq!(resp.headers()[header::CONTENT_TYPE], mime);
        assert_eq!(resp.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(resp.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        let bytes = resp.bytes().await.unwrap();
        assert!(bytes.starts_with(magic), "{path}");
    }
    for (path, status) in [
        ("articles/2/cover", 404),
        ("articles/99/cover", 404),
        ("articles/1/images/3", 404),
        ("articles/1/images/0", 404),
        ("articles/1/images/2", 404),
        ("articles/1/images/99", 404),
        ("articles/99/images/1", 404),
        ("articles/1/images/-1", 400),
        ("articles/1/images/abc", 400),
        ("articles/1/videos/2", 404),
        ("articles/1/videos/1", 404),
        ("articles/1/videos/99", 404),
        ("articles/99/videos/4", 404),
        ("articles/1/videos/-1", 400),
        ("articles/1/videos/abc", 400),
    ] {
        s.get(path, status).await;
    }
    let video_url = s.url("/api/v1/articles/1/videos/4");
    let expected_video = b"\0\0\0\x18ftypisom\0\0\0\0isommp42tail!";
    let head = s
        .client
        .head(&video_url)
        .bearer_auth(TOKEN)
        .header(header::RANGE, "bytes=0-3")
        .send()
        .await
        .unwrap();
    assert_eq!(head.status(), 200);
    assert_eq!(head.headers()[header::CONTENT_TYPE], "video/mp4");
    assert_eq!(head.headers()[header::ACCEPT_RANGES], "bytes");
    assert_eq!(head.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(head.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(
        head.headers()[header::CONTENT_LENGTH],
        expected_video.len().to_string()
    );
    assert!(head.bytes().await.unwrap().is_empty());
    let full = s
        .client
        .get(&video_url)
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(full.status(), 200);
    assert_eq!(full.bytes().await.unwrap().as_ref(), expected_video);
    let partial = s
        .client
        .get(&video_url)
        .bearer_auth(TOKEN)
        .header(header::RANGE, "bytes=-5")
        .send()
        .await
        .unwrap();
    assert_eq!(partial.status(), 206);
    assert_eq!(
        partial.headers()[header::CONTENT_RANGE],
        format!(
            "bytes {}-{}/{}",
            expected_video.len() - 5,
            expected_video.len() - 1,
            expected_video.len()
        )
    );
    assert_eq!(partial.bytes().await.unwrap().as_ref(), b"tail!");
    let if_range = s
        .client
        .get(&video_url)
        .bearer_auth(TOKEN)
        .header(header::RANGE, "bytes=0-3")
        .header(header::IF_RANGE, "\"etag\"")
        .send()
        .await
        .unwrap();
    assert_eq!(if_range.status(), 200);
    assert_eq!(if_range.bytes().await.unwrap().as_ref(), expected_video);
    let bad_range = s
        .client
        .get(&video_url)
        .bearer_auth(TOKEN)
        .header(header::RANGE, "bytes=999-")
        .send()
        .await
        .unwrap();
    assert_eq!(bad_range.status(), 416);
    assert_eq!(
        bad_range.headers()[header::CONTENT_RANGE],
        format!("bytes */{}", expected_video.len())
    );
    // Corrupted video header, corrupted image, and >32 MiB image must all report available=false and 404.
    let img_path = s._dir.path().join("secret-root/secret/secret.jpg");
    let orig_img = std::fs::read(&img_path).unwrap();
    let vid_path = s._dir.path().join("secret-root/secret/secret-video.mp4");
    let orig_vid = std::fs::read(&vid_path).unwrap();
    std::fs::write(&vid_path, b"not-a-valid-mp4").unwrap();
    std::fs::write(&img_path, b"not-a-valid-image").unwrap();
    let degraded = s.get("articles/1?format=json", 200).await;
    assert_eq!(degraded["blocks"][1]["available"], false);
    assert_eq!(degraded["blocks"][4]["available"], false);
    assert_eq!(degraded["images"][1]["available"], false);
    assert_eq!(degraded["videos"][1]["available"], false);
    s.get("articles/1/images/1", 404).await;
    s.get("articles/1/videos/4", 404).await;
    // Keep valid JPEG magic header so the >32 MiB test exercises the size limit, not magic checks.
    std::fs::write(&img_path, &orig_img).unwrap();
    let big = std::fs::OpenOptions::new()
        .write(true)
        .open(&img_path)
        .unwrap();
    big.set_len(32 * 1024 * 1024).unwrap();
    drop(big);
    assert_eq!(
        s.get("articles/1", 200).await["images"][1]["available"],
        true
    );
    let exact_limit = s
        .client
        .get(s.url("/api/v1/articles/1/images/1"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(exact_limit.status(), 200);
    assert_eq!(exact_limit.bytes().await.unwrap().len(), 32 * 1024 * 1024);
    let too_big = std::fs::OpenOptions::new()
        .write(true)
        .open(&img_path)
        .unwrap();
    too_big.set_len(32 * 1024 * 1024 + 1).unwrap();
    drop(too_big);
    assert_eq!(
        s.get("articles/1", 200).await["images"][1]["available"],
        false
    );
    s.get("articles/1/images/1", 404).await;
    std::fs::write(&img_path, orig_img).unwrap();
    std::fs::write(&vid_path, orig_vid).unwrap();
    s.get("articles/%FF", 400).await;
    s.get("articles/1?format=html", 400).await;
    s.get("articles/99", 404).await;
    let path = "/api/v1/articles/batch";
    let b = s.post(path, json!({"ids":["2","99","1","2"]}), 200).await;
    assert_eq!(b["total"], 2);
    assert_eq!(b["items"][0]["id"], "2");
    assert_eq!(b["missingIds"], json!(["99"]));
    let b=s.post(path,json!({"filter":{"author":["Alice","Bob"],"from":1000,"sort":"likes"},"limit":1,"format":"json"}),200).await;
    assert_eq!(b["items"], json!([v]));
    for bad in [
        json!({"ids":[]}),
        json!({"ids":vec!["1";21]}),
        json!({"ids":["1"],"filter":{}}),
        json!({"filter":{},"limit":21}),
        json!({"filter":{"offset":0}}),
    ] {
        s.post(path, bad, 400).await;
    }
    let metrics = s.get("articles/1/metrics", 200).await;
    assert_eq!(
        metrics,
        json!({"articleId":"1","collectedMs":200,"collectedRaw":"new","views":11,"likes":12,"bookmarks":13,"replies":14,"reposts":15})
    );
    assert_eq!(s.get("articles/3/metrics", 200).await, Value::Null);
    s.get("articles/99/metrics", 404).await;
    let path = "/api/v1/articles/metrics/batch";
    let b = s.post(path, json!({"ids":["3","99","1","1"]}), 200).await;
    assert_eq!(
        b["items"],
        json!([{"articleId":"3","found":true,"metrics":null},{"articleId":"99","found":false,"metrics":null},{"articleId":"1","found":true,"metrics":metrics},{"articleId":"1","found":true,"metrics":metrics}])
    );
    s.post(path, json!({"ids":vec!["1";101]}), 400).await;
    s.post(path, json!({"ids":vec!["1";100]}), 200).await;
    s.listener.stop().await;
}
#[tokio::test]
async fn mcp_protocol_and_tools() {
    let s = TestServer::new().await;
    for version in ["2025-03-26", "2025-06-18"] {
        assert_eq!(
            s.rpc("initialize", json!({"protocolVersion":version}))
                .await["protocolVersion"],
            version
        );
    }
    let notification = s
        .client
        .post(s.url("/mcp"))
        .bearer_auth(TOKEN)
        .json(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
        .send()
        .await
        .unwrap();
    assert_eq!(notification.status(), 202);
    assert_eq!(s.rpc("ping", json!({})).await, json!({}));
    let tools = s.rpc("tools/list", json!({})).await;
    let tools = tools["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 16);
    for name in [
        "list_youtube_videos",
        "get_youtube_video",
        "list_bilibili_videos",
        "get_bilibili_video",
    ] {
        assert!(tools.iter().any(|tool| tool["name"] == name), "{name}");
    }
    for (tool, good, bad, expected) in [
        ("list_authors", json!({}), json!({"q":1}), "articleCount"),
        (
            "list_articles",
            json!({"author":["Alice"],"from":1000}),
            json!({"limit":200}),
            "Rust 最新",
        ),
        (
            "get_article",
            json!({"id":"1"}),
            json!({"id":"99"}),
            "新正文",
        ),
        (
            "get_articles_batch",
            json!({"author":"Alice"}),
            json!({"ids":[]}),
            "新正文",
        ),
        (
            "get_article_metrics",
            json!({"id":"1"}),
            json!({"id":"1","ids":["1"]}),
            "likes",
        ),
        (
            "get_article_metrics",
            json!({"ids":["1","2"]}),
            json!({}),
            "found",
        ),
    ] {
        for (args, err) in [(good, false), (bad, true)] {
            let result = s
                .rpc("tools/call", json!({"name":tool,"arguments":args}))
                .await;
            assert_eq!(result["isError"], err, "{tool}: {result}");
            let text = result["content"][0]["text"].as_str().unwrap();
            assert!(!text.contains("secret"));
            if !err {
                assert!(text.contains(expected), "{tool}: {text}")
            }
        }
    }
    for (args, expected_kind, expected_pos, mime, magic) in [
        (
            json!({"id":"1","cover":true}),
            "cover",
            Value::Null,
            "image/png",
            &b"\x89PNG\r\n\x1a\n"[..],
        ),
        (
            json!({"id":"1","position":1}),
            "block",
            json!(1),
            "image/jpeg",
            &b"\xff\xd8\xff"[..],
        ),
    ] {
        let result = s
            .rpc(
                "tools/call",
                json!({"name":"get_article_image","arguments":args}),
            )
            .await;
        assert_eq!(result["isError"], false, "{result}");
        let items = result["content"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        let meta_text = items[0]["text"].as_str().unwrap();
        assert!(!meta_text.contains("secret"));
        let meta: Value = serde_json::from_str(meta_text).unwrap();
        assert_eq!(meta["articleId"], "1");
        assert_eq!(meta["kind"], expected_kind);
        assert_eq!(meta["position"], expected_pos);
        assert_eq!(meta["mimeType"], mime);
        assert_eq!(items[1]["type"], "image");
        assert_eq!(items[1]["mimeType"], mime);
        let bytes = STANDARD.decode(items[1]["data"].as_str().unwrap()).unwrap();
        assert_eq!(meta["bytes"], bytes.len());
        assert!(bytes.starts_with(magic));
    }
    for bad in [
        json!({"id":"1"}),
        json!({"id":"1","cover":true,"position":1}),
        json!({"id":"1","cover":false}),
        json!({"id":"1","position":-1}),
        json!({"id":"1","position":3}),
        json!({"id":"2","cover":true}),
        json!({"id":"99","cover":true}),
    ] {
        let result = s
            .rpc(
                "tools/call",
                json!({"name":"get_article_image","arguments":bad}),
            )
            .await;
        assert_eq!(result["isError"], true, "{bad}: {result}");
        let text = result["content"][0]["text"].as_str().unwrap();
        assert!(!text.contains("secret"));
        assert!(!text.contains("/private"));
    }
    for (tool, bad) in [
        ("get_article_video_info", json!({"id":"1","position":-1})),
        ("get_article_video_info", json!({"id":"1","position":2})),
        ("get_article_video_info", json!({"id":"1","position":1})),
        ("get_article_video_info", json!({"id":"99","position":4})),
        (
            "get_article_video_frames",
            json!({"id":"1","position":4,"count":2,"timestamps":[0.5]}),
        ),
        (
            "get_article_video_frames",
            json!({"id":"1","position":4,"count":0}),
        ),
        (
            "get_article_video_frames",
            json!({"id":"1","position":4,"count":9}),
        ),
        (
            "get_article_video_frames",
            json!({"id":"1","position":4,"timestamps":[]}),
        ),
        (
            "get_article_video_frames",
            json!({"id":"1","position":4,"timestamps":[-0.1]}),
        ),
        ("get_article_video_frames", json!({"id":"1","position":2})),
        ("get_article_video_frames", json!({"id":"99","position":4})),
    ] {
        let result = s
            .rpc("tools/call", json!({"name":tool,"arguments":bad}))
            .await;
        assert_eq!(result["isError"], true, "{tool} {bad}: {result}");
        let text = result["content"][0]["text"].as_str().unwrap();
        assert!(!text.contains("secret"));
        assert!(!text.contains("/private"));
    }
    #[cfg(target_os = "linux")]
    if std::path::Path::new("/usr/bin/ffmpeg").is_file()
        && std::path::Path::new("/usr/bin/ffprobe").is_file()
    {
        let video_path = s._dir.path().join("secret-root/secret/secret-video.mp4");
        let status = std::process::Command::new("/usr/bin/ffmpeg")
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=320x240:rate=10",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-movflags",
                "+faststart",
            ])
            .arg(&video_path)
            .status()
            .unwrap();
        assert!(status.success());

        let info_res = s
            .rpc(
                "tools/call",
                json!({"name":"get_article_video_info","arguments":{"id":"1","position":4}}),
            )
            .await;
        assert_eq!(info_res["isError"], false, "{info_res}");
        let info_text = info_res["content"][0]["text"].as_str().unwrap();
        assert!(!info_text.contains("secret"));
        let info: Value = serde_json::from_str(info_text).unwrap();
        assert_eq!(info["articleId"], "1");
        assert_eq!(info["position"], 4);
        assert_eq!(info["mimeType"], "video/mp4");
        assert_eq!(info["width"], 320);
        assert_eq!(info["height"], 240);
        assert_eq!(info["hasAudio"], true);
        assert!(info["durationSeconds"].as_f64().unwrap() >= 1.8);
        assert!(info["bytes"].as_u64().unwrap() > 1000);

        let frames_res = s
            .rpc(
                "tools/call",
                json!({"name":"get_article_video_frames","arguments":{"id":"1","position":4,"count":3}}),
            )
            .await;
        assert_eq!(frames_res["isError"], false, "{frames_res}");
        let items = frames_res["content"].as_array().unwrap();
        assert_eq!(items.len(), 4);
        let meta_text = items[0]["text"].as_str().unwrap();
        assert!(!meta_text.contains("secret"));
        let meta: Value = serde_json::from_str(meta_text).unwrap();
        assert_eq!(meta["articleId"], "1");
        assert_eq!(meta["position"], 4);
        assert_eq!(meta["frameCount"], 3);
        let meta_frames = meta["frames"].as_array().unwrap();
        assert_eq!(meta_frames.len(), 3);
        for (i, item) in items[1..].iter().enumerate() {
            assert_eq!(item["type"], "image");
            assert_eq!(item["mimeType"], "image/jpeg");
            let bytes = STANDARD.decode(item["data"].as_str().unwrap()).unwrap();
            assert!(bytes.starts_with(b"\xff\xd8\xff"));
            assert_eq!(meta_frames[i]["index"], i);
            assert_eq!(meta_frames[i]["bytes"], bytes.len());
        }

        let exact_res = s
            .rpc(
                "tools/call",
                json!({"name":"get_article_video_frames","arguments":{"id":"1","position":4,"timestamps":[0.2,1.95,2.0]}}),
            )
            .await;
        assert_eq!(exact_res["isError"], false, "{exact_res}");
        let exact_items = exact_res["content"].as_array().unwrap();
        assert_eq!(exact_items.len(), 4);
        let exact_meta: Value =
            serde_json::from_str(exact_items[0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(exact_meta["frameCount"], 3);
        assert_eq!(exact_meta["frames"][0]["timestampSeconds"], 0.2);
        for (i, item) in exact_items[1..].iter().enumerate() {
            let bytes = STANDARD.decode(item["data"].as_str().unwrap()).unwrap();
            assert!(bytes.starts_with(b"\xff\xd8\xff"));
            assert!(
                exact_meta["frames"][i]["timestampSeconds"]
                    .as_f64()
                    .unwrap()
                    <= 2.0
            );
        }

        let oob = s
            .rpc(
                "tools/call",
                json!({"name":"get_article_video_frames","arguments":{"id":"1","position":4,"timestamps":[2.01]}}),
            )
            .await;
        assert_eq!(oob["isError"], true, "{oob}");

        // 0.5s 10fps short video overview must decode all 4 frames without empty-frame failure.
        let status = std::process::Command::new("/usr/bin/ffmpeg")
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=0.5:size=160x120:rate=10",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "+faststart",
            ])
            .arg(&video_path)
            .status()
            .unwrap();
        assert!(status.success());
        let short_res = s
            .rpc(
                "tools/call",
                json!({"name":"get_article_video_frames","arguments":{"id":"1","position":4,"count":4}}),
            )
            .await;
        assert_eq!(short_res["isError"], false, "{short_res}");
        let short_items = short_res["content"].as_array().unwrap();
        assert_eq!(short_items.len(), 5);
        let short_frames: Vec<Vec<u8>> = short_items[1..]
            .iter()
            .map(|item| {
                let bytes = STANDARD.decode(item["data"].as_str().unwrap()).unwrap();
                assert!(bytes.starts_with(b"\xff\xd8\xff"));
                bytes
            })
            .collect();
        assert_ne!(
            short_frames[2], short_frames[3],
            "last two frames of dynamic 0.5s 10fps video must be distinct"
        );

        // Audio-only MP4 must be rejected cleanly by both probe and frame extraction.
        let status = std::process::Command::new("/usr/bin/ffmpeg")
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1",
                "-c:a",
                "aac",
                "-movflags",
                "+faststart",
            ])
            .arg(&video_path)
            .status()
            .unwrap();
        assert!(status.success());
        for tool in ["get_article_video_info", "get_article_video_frames"] {
            let res = s
                .rpc(
                    "tools/call",
                    json!({"name":tool,"arguments":{"id":"1","position":4}}),
                )
                .await;
            assert_eq!(res["isError"], true, "{tool}: {res}");
            let text = res["content"][0]["text"].as_str().unwrap();
            assert!(!text.contains("secret"));
        }
    }
    s.listener.stop().await;
}
#[tokio::test]
async fn rebind_token_conflict_and_restart() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let server = ApiServerHandle::startup(data.to_owned()).await;
    assert!(matches!(server.state().await.1, ApiServiceRuntime::Stopped));
    let port = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut config = ApiServiceConfig {
        host: "127.0.0.1".into(),
        port,
        token: TOKEN.into(),
        enabled: true,
    };
    server.save(config.clone()).await.unwrap();
    let client = Client::builder().no_proxy().build().unwrap();
    let request = |p| client.get(format!("http://127.0.0.1:{p}/api/v1/authors"));
    check(request(port).bearer_auth(TOKEN), 200).await;
    config.token = "another-test-only-token".into();
    server.save(config.clone()).await.unwrap();
    check(request(port).bearer_auth(TOKEN), 401).await;
    let occupied = TcpListener::bind("127.0.0.1:0").await.unwrap();
    config.port = occupied.local_addr().unwrap().port();
    assert!(server.save(config.clone()).await.is_err());
    assert_eq!(api_config::load(data).unwrap().port, port);
    check(request(port).bearer_auth(&config.token), 200).await;
    let other = ApiServerHandle::startup(data.to_owned()).await;
    assert!(matches!(
        other.state().await.1,
        ApiServiceRuntime::Failed(_)
    ));
    drop(occupied);
    server.save(config.clone()).await.unwrap();
    check(request(config.port).bearer_auth(&config.token), 200).await;
    assert!(TcpListener::bind(("127.0.0.1", port)).await.is_ok());
    server.shutdown().await;
    let restarted = ApiServerHandle::startup(data.to_owned()).await;
    check(request(config.port).bearer_auth(&config.token), 200).await;
    config.enabled = false;
    restarted.save(config.clone()).await.unwrap();
    assert!(TcpListener::bind(("127.0.0.1", config.port)).await.is_ok());
    assert!(!api_config::load(data).unwrap().enabled);
}

#[tokio::test]
async fn stalled_video_readers_reclaim_stream_permits_on_write_idle_timeout() {
    use tokio::{io::AsyncWriteExt, net::TcpSocket};
    let dir = tempfile::tempdir().unwrap();
    seed_api_fixture(dir.path()).unwrap();
    let vid_path = dir.path().join("secret-root/secret/secret-video.mp4");
    let header = b"\0\0\0\x18ftypisom\0\0\0\0isommp42";
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(&vid_path)
        .unwrap();
    std::io::Write::write_all(&mut file, header).unwrap();
    file.set_len(64 * 1024 * 1024).unwrap();
    drop(file);

    let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = socket.local_addr().unwrap();
    let listener = Listener::start_with_idle_timeout(
        socket,
        dir.path().to_owned(),
        &ApiServiceConfig {
            token: TOKEN.into(),
            ..Default::default()
        },
        std::time::Duration::from_millis(250),
    );
    let mut peers = Vec::new();
    for _ in 0..16 {
        let tcp = TcpSocket::new_v4().unwrap();
        tcp.set_recv_buffer_size(4096).unwrap();
        let mut peer = tcp.connect(addr).await.unwrap();
        let req = format!(
            "GET /api/v1/articles/1/videos/4 HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {TOKEN}\r\n\r\n"
        );
        peer.write_all(req.as_bytes()).await.unwrap();
        peers.push(peer);
    }
    let client = Client::builder().no_proxy().build().unwrap();
    let url = format!("http://{addr}/api/v1/articles/1/videos/4");
    // Wait until all 16 stream slots are saturated by the unread peers -> 503.
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let status = client
                .get(&url)
                .bearer_auth(TOKEN)
                .header(header::RANGE, "bytes=0-3")
                .send()
                .await
                .unwrap()
                .status();
            if status == 503 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("16 stalled readers should saturate stream permits");
    // Without peers reading anything, write-idle timeout must close them and free slots.
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let resp = client
                .get(&url)
                .bearer_auth(TOKEN)
                .header(header::RANGE, "bytes=0-3")
                .send()
                .await
                .unwrap();
            if resp.status() == 206 {
                assert_eq!(resp.bytes().await.unwrap().as_ref(), &header[..4]);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("write-idle timeout must reclaim stalled video stream permits");
    drop(peers);
    listener.stop().await;
}
