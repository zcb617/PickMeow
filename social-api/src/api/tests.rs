use super::{ApiServerHandle, ApiServiceConfig, ApiServiceRuntime, Listener, TcpListener};
use reqwest::{Client, RequestBuilder};
use serde_json::{json, Value};
use social_service::services::{api_config, archive::seed_api_fixture};
use tempfile::TempDir;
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
async fn filters_sort_and_pages() {
    let s = TestServer::new().await;
    let authors = s.get("authors", 200).await;
    assert_eq!(authors.as_array().unwrap().len(), 2);
    assert_eq!(
        authors[0],
        json!({"platform":"x","handle":"@Alice","author":"小明","following":true,"articleCount":2,"latestPublishedMs":3000,"latestPublished":"1970-01-01T00:00:03Z"})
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
    let v = s.get("articles/1", 200).await;
    assert_eq!(v["collectedMs"], 20);
    assert!(v["markdown"]
        .as_str()
        .unwrap()
        .ends_with("新正文\n\n[图片]\n\n[视频]"));
    assert_eq!(v["blocks"], Value::Null);
    let v = s.get("articles/1?format=json", 200).await;
    assert_eq!(v["markdown"], Value::Null);
    assert_eq!(
        v["blocks"],
        json!([{"kind":"text","text":"新正文"},{"kind":"image","text":null},{"kind":"video","text":null}])
    );
    for (id, text) in [("2", "预览"), ("3", "回退正文")] {
        assert!(s.get(&format!("articles/{id}"), 200).await["markdown"]
            .as_str()
            .unwrap()
            .ends_with(text));
    }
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
    assert_eq!(tools["tools"].as_array().unwrap().len(), 5);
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
