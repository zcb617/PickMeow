//! All fixtures live in the TestServer temporary directory, never in an application library.
use super::{check, tool_args, tool_json, TestServer, TOKEN};
use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::{Local, TimeZone};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::fs;

const BASE: i64 = 1767225600000;
fn post(id: &str, handle: &str, at: i64, n: Option<u64>) -> Value {
    json!({"id":id,"url":format!("https://x.com/{handle}/status/{id}"),"text":format!("正文 {id} OUTER"),"published_ms":at,
        "author":{"handle":handle,"name":format!("作者 {handle}"),"url":null},"media":[],
        "metrics":{"views":n,"likes":n,"bookmarks":n,"replies":n,"reposts":n,"quotes":n},
        "replying_to":null,"quote":null,"reposted_by":null})
}
fn put(db: &Connection, p: &Value, favorite: bool) {
    db.execute(
        "INSERT INTO short_posts(post_id,payload,favorite_ms) VALUES(?1,?2,?3)",
        params![
            p["id"].as_str().unwrap(),
            p.to_string(),
            favorite.then_some(1)
        ],
    )
    .unwrap();
}
fn update(db: &Connection, p: &Value) {
    db.execute(
        "UPDATE short_posts SET payload=?2 WHERE post_id=?1",
        params![p["id"].as_str().unwrap(), p.to_string()],
    )
    .unwrap();
}
fn seed(s: &TestServer) -> Connection {
    let db = Connection::open(s._dir.path().join("library.sqlite")).unwrap();
    db.execute_batch("INSERT INTO followed_accounts(platform,handle,handle_key,display_name,profile_url,is_following,collection_enabled) VALUES
        ('x','ShortOnly','shortonly','仅短文作者','https://x.com/ShortOnly',1,1),
        ('x','Carol','carol','转推人','https://x.com/Carol',1,1),
        ('youtube','ShortOnly','shortonly','同名频道','https://youtube.com/@ShortOnly',1,0),
        ('bilibili','ShortOnly','shortonly','同名UP','https://space.bilibili.com/100',1,0);") .unwrap();
    for (id, handle, t, n) in [
        ("100", "Alice", 0, Some(10)),
        ("101", "ShortOnly", 1, Some(0)),
        ("102", "ShortOnly", 2, None),
        ("103", "Alice", 2, Some(10)),
        ("104", "Alice", 2, Some(10)),
        ("105", "Ghost", 3, Some(20)),
    ] {
        let mut p = post(id, handle, BASE + t, n);
        if id == "100" {
            let mut quote = post("90", "@Bob", BASE - 1000, Some(3));
            let mut inner = post("89", "@@Deep", BASE - 2000, None);
            inner["text"] = json!("最内层 NEEDLE");
            inner["url"] = json!("file:///private/quoted");
            inner["media"] = json!([{"kind":"photo","url":"https://pbs.twimg.com/media/q.jpg","thumbnail_url":null,"width":1200,"height":800,"duration":null}]);
            quote["quote"] = inner;
            p["quote"] = quote;
            p["metrics"] = post("100", "Alice", 0, Some(777))["metrics"].clone();
            p["text"] = json!(format!("{}😀", "中".repeat(499)));
            p["replying_to"] =
                json!({"handle":"@@Other","post_id":"88","url":"https://x.com/Other/status/88"});
        }
        if id == "101" {
            p["text"] = json!(format!("{}😀中", "文".repeat(499)));
        }
        if id == "102" {
            p["url"] = json!("file:///private/root");
        }
        put(&db, &p, id == "100");
    }
    db.execute("INSERT INTO short_post_sources(post_id,account_id,reposted_by_json) SELECT '100',id,?1 FROM followed_accounts WHERE platform='x' AND handle_key='carol'", [json!({"handle":"@@Carol","name":"转推人","url":null}).to_string()]).unwrap();
    db.execute("INSERT INTO short_post_sources(post_id,account_id,reposted_by_json) SELECT '100',id,?1 FROM followed_accounts WHERE platform='x' AND handle_key='jack'", [json!({"handle":"carol","name":"同一转推人","url":null}).to_string()]).unwrap();
    db.execute_batch("INSERT INTO short_post_tasks(id,from_ms,to_ms,started_ms,status,trigger) VALUES(99,0,1,1,'success','manual'),(100,0,1,1,'success','manual');
        INSERT INTO short_post_task_authors(task_id,account_id,handle,from_ms,status) VALUES(99,1,'Alice',0,'success'),(100,1,'Alice',0,'success');").unwrap();
    // Payload is deliberately stale: the external projection must use the newest snapshot.
    let latest = post("100", "Alice", 0, Some(10))["metrics"].clone();
    let old = post("100", "Alice", 0, Some(999))["metrics"].clone();
    db.execute("INSERT INTO short_post_metrics(task_id,account_id,post_id,observed_ms,metrics_json) VALUES(99,1,'100',100,?1),(100,1,'100',200,?2)", params![old.to_string(),latest.to_string()]).unwrap();
    db.execute_batch("INSERT INTO x_reply_scans(root_id,last_attempt_ms,platform_count,finished) VALUES('100',300,99,1);").unwrap();
    for (id, parent, handle, t, likes, text) in [
        ("201", "100", "@Alice", 1, Some(5), "配置补充 PAIN"),
        ("202", "201", "reader", 2, Some(5), "配置问题 PAIN"),
        ("203", "100", "alice", 2, None, "未知赞 PAIN"),
        ("204", "100", "Other", 3, Some(0), "其他反馈"),
        ("205", "100", "@@ALICE", 2, Some(5), "配置补充 pain"),
    ] {
        let mut p = post(id, handle, BASE + t, likes);
        p["text"] = json!(text);
        p["replying_to"] = json!({"handle":"@@Alice","post_id":parent,"url":null});
        db.execute(
            "INSERT INTO x_replies(root_id,post_id,parent_id,payload) VALUES('100',?1,?2,?3)",
            params![id, parent, p.to_string()],
        )
        .unwrap();
    }
    db
}
fn ids(v: &Value) -> Vec<&str> {
    v["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect()
}
async fn both(s: &TestServer, route: &str, name: &str, args: Value) -> Value {
    let query: Vec<_> = args
        .as_object()
        .unwrap()
        .iter()
        .map(|(key, value)| {
            let value = match value {
                Value::String(s) => s.clone(),
                Value::Array(values) => values
                    .iter()
                    .map(|v| v.as_str().unwrap())
                    .collect::<Vec<_>>()
                    .join(","),
                value => value.to_string(),
            };
            (key.clone(), value)
        })
        .collect();
    let mut url = reqwest::Url::parse(&s.url(route)).unwrap();
    url.query_pairs_mut().extend_pairs(query);
    let rest = check(s.client.get(url).bearer_auth(TOKEN), 200).await["data"].clone();
    let mcp = tool_json(s.rpc("tools/call", tool_args(name, args)).await);
    assert_eq!(rest, mcp);
    mcp
}
async fn list(s: &TestServer, args: Value) -> Value {
    both(s, "/api/v1/short-posts", "list_short_posts", args).await
}
async fn comments(s: &TestServer, args: Value) -> Value {
    both(s, "/api/v1/comments", "list_comments", args).await
}
async fn error(s: &TestServer, name: &str, args: Value) -> String {
    let result = s.rpc("tools/call", tool_args(name, args)).await;
    assert_eq!(result["isError"], true, "{result}");
    result["content"][0]["text"].as_str().unwrap().into()
}

#[tokio::test]
async fn x_authors_keep_legacy_filters_and_add_content_without_cross_platform_counts() {
    let s = TestServer::new().await;
    let _db = seed(&s);
    for query in ["", "?onlyWithArticles=true"] {
        let rows = s.get(&format!("authors{query}"), 200).await;
        assert!(!rows
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["handle"] == "@ShortOnly"));
    }
    let old_all = s.get("authors?onlyWithArticles=false", 200).await;
    assert!(!old_all
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["handle"] == "@Ghost"));
    let rows = s.get("authors?onlyWithContent=true", 200).await;
    let rows = rows.as_array().unwrap();
    let short = rows
        .iter()
        .find(|a| a["handle"] == "@ShortOnly" && a["platform"] == "x")
        .unwrap();
    assert_eq!(
        (
            short["articleCount"].clone(),
            short["shortPostCount"].clone()
        ),
        (json!(0), json!(2))
    );
    assert!(short["latestPublishedMs"].is_null());
    assert!(rows.iter().any(|a| a["handle"] == "@Ghost"));
    let all = s.get("authors?onlyWithContent=false", 200).await;
    let all = all.as_array().unwrap();
    for platform in ["youtube", "bilibili"] {
        let row = all
            .iter()
            .find(|a| a["handle"] == "@ShortOnly" && a["platform"] == platform)
            .unwrap();
        assert_eq!(row["shortPostCount"], 0);
    }
    let alice = all
        .iter()
        .find(|a| a["handle"] == "@Alice" && a["platform"] == "x")
        .unwrap();
    assert_eq!(alice["latestPublishedMs"], 3000);
    assert_eq!(alice["shortPostCount"], 3);
    for args in [
        json!({"onlyWithArticles":true,"onlyWithContent":true}),
        json!({"onlyWithArticles":false,"onlyWithContent":false}),
    ] {
        error(&s, "list_authors", args).await;
    }
    s.get("authors?onlyWithArticles=false&onlyWithContent=true", 400)
        .await;
    assert_eq!(
        s.get("authors?onlyWithContent=true", 200).await,
        tool_json(
            s.rpc(
                "tools/call",
                tool_args("list_authors", json!({"onlyWithContent":true}))
            )
            .await
        )
    );
    s.listener.stop().await;
}

#[tokio::test]
async fn x_short_lists_share_transport_contract_author_reposts_filters_and_unicode() {
    let s = TestServer::new().await;
    let _db = seed(&s);
    let default = list(&s, json!({})).await;
    assert_eq!(default, s.get("short-posts", 200).await);
    assert_eq!(ids(&default), ["105", "104", "103", "102", "101", "100"]);
    assert_eq!(default["limit"], 20);
    assert_eq!(default["offset"], 0);
    assert_eq!(list(&s, json!({"author":"@carol"})).await["total"], 0);
    for args in [
        json!({"author":" @@CAROL ","includeReposts":true}),
        json!({"author":"转推","includeReposts":true}),
    ] {
        let page = list(&s, args).await;
        assert_eq!(ids(&page), ["100"]);
        assert_eq!(
            page["items"][0]["reposters"],
            json!([{"handle":"@carol","name":"同一转推人"}])
        );
    }
    assert_eq!(
        list(&s, json!({"author":[" alice "," @ShortOnly ","", "@@"]})).await["total"],
        5
    );
    assert_eq!(list(&s, json!({"author":" , @, "})).await["total"], 6);
    assert_eq!(list(&s, json!({"author":"作者 ghost"})).await["total"], 1);
    assert_eq!(list(&s, json!({"includeReposts":true})).await, default);
    for args in [
        json!({"q":" needle "}),
        json!({"hasQuote":true}),
        json!({"favorite":true}),
        json!({"q":"NEEDLE","hasQuote":true,"favorite":true}),
    ] {
        assert_eq!(ids(&list(&s, args).await), ["100"]);
    }
    assert_eq!(list(&s, json!({"q":"outer"})).await["total"], 5);
    for args in [json!({"hasQuote":false}), json!({"favorite":false})] {
        assert_eq!(list(&s, args).await["total"], 5);
    }
    assert_eq!(list(&s, json!({"q":"   "})).await["total"], 6);
    let small = list(
        &s,
        json!({"author":"alice","sort":"published","order":"asc"}),
    )
    .await;
    let p = &small["items"][0];
    assert_eq!(p["text"].as_str().unwrap().chars().count(), 500);
    assert_eq!(p["textTruncated"], false);
    assert_eq!(p["hasQuote"], true);
    assert_eq!(p["quoteAuthor"]["handle"], "@Bob");
    assert_eq!(p["metrics"]["likes"], "10");
    assert_eq!(p["metrics"]["replies"], "10");
    assert_eq!(p["collectedRepliesCount"], 5);
    let p = list(&s, json!({"author":"shortonly","order":"asc"})).await;
    assert_eq!(p["items"][0]["textTruncated"], true);
    assert_eq!(p["items"][0]["text"].as_str().unwrap().chars().count(), 500);
    assert!(!p["items"][0]["text"].as_str().unwrap().ends_with('…'));
    assert_eq!(p["items"][1]["sourceUrl"], "");
    assert!(p["items"][1]["quoteAuthor"].is_null());
    assert_eq!(p["items"][1]["reposters"], json!([]));
    s.listener.stop().await;
}

#[tokio::test]
async fn x_short_time_boundaries_thresholds_all_sorts_nulls_ties_and_paging() {
    let s = TestServer::new().await;
    let _db = seed(&s);
    for args in [
        json!({"from":BASE+1,"to":BASE+2}),
        json!({"from":"2026-01-01T00:00:00.001Z","to":"2026-01-01T08:00:00.002+08:00"}),
    ] {
        assert_eq!(ids(&list(&s, args).await), ["104", "103", "102", "101"]);
    }
    let day = Local
        .timestamp_millis_opt(BASE)
        .unwrap()
        .format("%Y-%m-%d")
        .to_string();
    assert_eq!(list(&s, json!({"from":day,"to":day})).await["total"], 6);
    for field in [
        "minViews",
        "minLikes",
        "minBookmarks",
        "minReplies",
        "minReposts",
        "minQuotes",
    ] {
        let mut args = json!({});
        args[field] = json!(1);
        assert_eq!(
            ids(&list(&s, args.clone()).await),
            ["105", "104", "103", "100"]
        );
        args[field] = json!(0);
        assert_eq!(list(&s, args.clone()).await["total"], 5);
        args[field] = json!(21);
        assert_eq!(list(&s, args).await["total"], 0);
    }
    for sort in [
        "views",
        "likes",
        "bookmarks",
        "replies",
        "reposts",
        "quotes",
    ] {
        assert_eq!(
            ids(&list(&s, json!({"sort":sort,"order":"asc"})).await),
            ["101", "104", "103", "100", "105", "102"]
        );
        assert_eq!(
            ids(&list(&s, json!({"sort":sort,"order":"desc"})).await),
            ["105", "104", "103", "100", "101", "102"]
        );
    }
    assert_eq!(
        ids(&list(&s, json!({"sort":"published","order":"asc"})).await),
        ["100", "101", "104", "103", "102", "105"]
    );
    assert_eq!(
        ids(&list(&s, json!({"sort":"published","order":"desc"})).await),
        ["105", "104", "103", "102", "101", "100"]
    );
    assert_eq!(
        ids(&list(&s, json!({"sort":"collectedReplies","order":"asc"})).await),
        ["105", "104", "103", "102", "101", "100"]
    );
    assert_eq!(
        ids(&list(&s, json!({"sort":"collectedReplies","order":"desc"})).await),
        ["100", "105", "104", "103", "102", "101"]
    );
    let page = list(&s, json!({"limit":2,"offset":1})).await;
    assert_eq!(ids(&page), ["104", "103"]);
    assert_eq!(page["total"], 6);
    assert_eq!(list(&s, json!({"offset":100})).await["items"], json!([]));
    assert_eq!(
        list(&s, json!({"limit":100})).await["items"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
    s.listener.stop().await;
}

#[tokio::test]
async fn x_short_detail_flattens_quotes_and_never_exposes_storage() {
    let s = TestServer::new().await;
    let db = seed(&s);
    let value = s.get("short-posts/100", 200).await;
    assert_eq!(
        value,
        tool_json(
            s.rpc(
                "tools/call",
                tool_args("get_short_post", json!({"id":"100"}))
            )
            .await
        )
    );
    assert_eq!(value["quotes"].as_array().unwrap().len(), 2);
    assert_eq!(value["quotes"][0]["id"], "90");
    assert_eq!(value["quotes"][1]["id"], "89");
    assert_eq!(value["quotes"][1]["author"]["handle"], "@Deep");
    assert_eq!(value["quotes"][1]["sourceUrl"], "");
    assert_eq!(
        value["quotes"][1]["media"][0],
        json!({"position":0,"kind":"image","width":1200,"height":800,"duration":null})
    );
    assert_eq!(value["replyingTo"]["handle"], "@Other");
    assert_eq!(value["metricsObservedMs"], 200);
    assert_eq!(
        value["replies"],
        json!({"collectedCount":5,"scanStatus":"ok","finished":true,"lastAttemptMs":300,"platformReplyCount":"99"})
    );
    let full = s.get("short-posts/101", 200).await;
    assert_eq!(full["text"].as_str().unwrap().chars().count(), 501);
    assert_eq!(full["quotes"], json!([]));
    assert!(full["metricsObservedMs"].is_null());
    assert_eq!(full["replies"]["scanStatus"], "not_collected");
    let mut p = post("9007199254740993123", "@@Big", BASE, Some(u64::MAX));
    p["local_media"] = json!({"private":"media-abc.jpg"});
    put(&db, &p, false);
    let huge = s.get("short-posts/9007199254740993123", 200).await;
    assert_eq!(huge["id"], "9007199254740993123");
    assert_eq!(huge["metrics"]["views"], u64::MAX.to_string());
    for forbidden in [
        "/private",
        "local_media",
        "media-abc.jpg",
        s._dir.path().to_str().unwrap(),
    ] {
        assert!(!huge.to_string().contains(forbidden));
    }
    assert_eq!(
        error(&s, "get_short_post", json!({"id":"999"})).await,
        "短文不存在"
    );
    s.get("short-posts/999", 404).await;
    s.listener.stop().await;
}

fn image_fixture(s: &TestServer, db: &Connection) -> Vec<(&'static str, Vec<u8>)> {
    let samples = vec![
        ("jpg", b"\xff\xd8\xffsample-jpeg".to_vec()),
        ("png", b"\x89PNG\r\n\x1a\nsample-png".to_vec()),
        ("gif", b"GIF89asample-gif".to_vec()),
        ("webp", b"RIFFxxxxWEBPsample".to_vec()),
    ];
    let dir = s._dir.path().join("采集数据/X短文/100");
    fs::create_dir_all(&dir).unwrap();
    let mut p: Value = serde_json::from_str(
        &db.query_row(
            "SELECT payload FROM short_posts WHERE post_id='100'",
            [],
            |r| r.get::<_, String>(0),
        )
        .unwrap(),
    )
    .unwrap();
    let mut media = Vec::new();
    let mut local = serde_json::Map::new();
    for (i, (ext, bytes)) in samples.iter().enumerate() {
        let url = format!("https://pbs.twimg.com/media/test{i}.{ext}?name=orig");
        let name = format!("media-token{i}.{ext}");
        fs::write(dir.join(&name), bytes).unwrap();
        media.push(json!({"kind":"photo","url":url,"thumbnail_url":null,"width":1200,"height":800,"duration":null}));
        local.insert(url, json!(name));
    }
    media.push(json!({"kind":"video","url":"https://video.twimg.com/movie.mp4","thumbnail_url":null,"width":640,"height":480,"duration":3}));
    local.insert(
        "https://video.twimg.com/movie.mp4".into(),
        json!("media-video.mp4"),
    );
    fs::write(dir.join("media-video.mp4"), b"0000ftypmp42").unwrap();
    media.push(json!({"kind":"other","url":null,"thumbnail_url":null,"width":null,"height":null,"duration":null}));
    p["media"] = json!(media);
    p["local_media"] = json!(local);
    update(db, &p);
    samples
}

#[tokio::test]
async fn x_short_images_return_local_bytes_and_safe_metadata_in_both_transports() {
    let s = TestServer::new().await;
    let db = seed(&s);
    let samples = image_fixture(&s, &db);
    for (position, ((_, bytes), mime)) in samples
        .iter()
        .zip(["image/jpeg", "image/png", "image/gif", "image/webp"])
        .enumerate()
    {
        let r = s
            .client
            .get(s.url(&format!("/api/v1/short-posts/100/images/{position}")))
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        assert_eq!(r.headers()["content-type"], mime);
        assert_eq!(r.headers()["content-length"], bytes.len().to_string());
        assert_eq!(r.headers()["cache-control"], "no-store");
        assert_eq!(r.headers()["x-content-type-options"], "nosniff");
        assert_eq!(r.bytes().await.unwrap().as_ref(), bytes);
        let r = s
            .rpc(
                "tools/call",
                tool_args(
                    "get_short_post_image",
                    json!({"id":"100","position":position}),
                ),
            )
            .await;
        assert_eq!(r["isError"], false);
        assert_eq!(r["content"].as_array().unwrap().len(), 2);
        let meta: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(
            meta,
            json!({"shortPostId":"100","position":position,"mimeType":mime,"bytes":bytes.len()})
        );
        assert_eq!(r["content"][1]["mimeType"], mime);
        assert_eq!(
            STANDARD
                .decode(r["content"][1]["data"].as_str().unwrap())
                .unwrap(),
            *bytes
        );
    }
    let detail = s.get("short-posts/100", 200).await;
    assert_eq!(detail["media"].as_array().unwrap().len(), 6);
    for i in 0..5 {
        assert_eq!(detail["media"][i]["available"], true);
        assert_eq!(detail["media"][i]["position"], i);
    }
    assert_eq!(detail["media"][5]["available"], false);
    assert_eq!(
        list(&s, json!({"favorite":true})).await["items"][0]["mediaCount"],
        json!({"images":4,"videos":1,"unsupported":1})
    );
    for forbidden in [
        "local_media",
        "media-token",
        "采集数据",
        s._dir.path().to_str().unwrap(),
    ] {
        assert!(!detail.to_string().contains(forbidden));
    }
    s.listener.stop().await;
}

#[tokio::test]
async fn x_short_images_reject_missing_video_corruption_symlinks_and_oversize_without_fallback() {
    let s = TestServer::new().await;
    let db = seed(&s);
    image_fixture(&s, &db);
    let dir = s._dir.path().join("采集数据/X短文/100");
    let server = &s;
    let assert_missing = |position: i64| async move {
        let s = server;
        assert_eq!(
            error(
                s,
                "get_short_post_image",
                json!({"id":"100","position":position})
            )
            .await,
            "图片不存在或未归档"
        );
        s.get(&format!("short-posts/100/images/{position}"), 404)
            .await;
        if position < 4 {
            assert_eq!(
                s.get("short-posts/100", 200).await["media"][position as usize]["available"],
                false
            );
        }
    };
    assert_missing(4).await;
    assert_missing(5).await;
    assert_missing(100).await;
    fs::remove_file(dir.join("media-token0.jpg")).unwrap();
    assert_missing(0).await;
    fs::write(dir.join("media-token1.png"), b"not-png").unwrap();
    assert_missing(1).await;
    fs::write(dir.join("media-token2.gif"), []).unwrap();
    assert_missing(2).await;
    let oversized = fs::OpenOptions::new()
        .write(true)
        .open(dir.join("media-token3.webp"))
        .unwrap();
    oversized.set_len(16 * 1024 * 1024 + 1).unwrap();
    assert_missing(3).await;
    #[cfg(unix)]
    {
        let outside = s._dir.path().join("outside.jpg");
        fs::write(&outside, b"\xff\xd8\xffoutside").unwrap();
        std::os::unix::fs::symlink(outside, dir.join("media-token0.jpg")).unwrap();
        assert_missing(0).await;
        // A symlinked parent is rejected as well, even when it points at a valid local image.
        fs::rename(&dir, dir.with_file_name("other")).unwrap();
        std::os::unix::fs::symlink(dir.with_file_name("other"), &dir).unwrap();
        assert_missing(0).await;
    }
    assert_eq!(
        error(&s, "get_short_post_image", json!({"id":"999","position":0})).await,
        "短文不存在"
    );
    s.get("short-posts/999/images/0", 404).await;
    s.listener.stop().await;
}

#[tokio::test]
async fn x_comments_cover_both_root_types_scan_states_priority_and_partial_failure() {
    let s = TestServer::new().await;
    let db = seed(&s);
    let page = comments(&s, json!({"id":"100"})).await;
    assert_eq!(page, s.get("comments?id=100", 200).await);
    assert_eq!(page["rootType"], "short_post");
    assert_eq!(page["rootAuthorHandle"], "@Alice");
    assert_eq!(page["limit"], 50);
    assert_eq!(page["offset"], 0);
    assert_eq!(page["platformReplyCount"], "99");
    assert_eq!(page["scanStatus"], "ok");
    assert_eq!(page["finished"], true);
    let empty = comments(&s, json!({"id":"1"})).await;
    assert_eq!(empty["rootType"], "article");
    assert_eq!(empty["scanStatus"], "not_collected");
    assert_eq!(empty["total"], 0);
    assert_eq!(empty["items"], json!([]));
    assert_eq!(empty["finished"], false);
    assert!(empty["lastAttemptMs"].is_null());
    assert!(empty["platformReplyCount"].is_null());
    db.execute_batch("UPDATE x_reply_scans SET error='private scan failure',finished=0 WHERE root_id='100';
        INSERT INTO x_reply_scans(root_id,finished,last_attempt_ms,platform_count) VALUES('1',0,500,3);
        INSERT INTO x_replies SELECT '1',post_id,parent_id,payload FROM x_replies WHERE root_id='100';").unwrap();
    let failed = comments(&s, json!({"id":"100"})).await;
    assert_eq!(failed["scanStatus"], "failed");
    assert_eq!(failed["total"], 5);
    assert_eq!(failed["finished"], false);
    assert!(!failed.to_string().contains("private scan failure"));
    let article = comments(&s, json!({"id":"1"})).await;
    assert_eq!(article["rootType"], "article");
    assert_eq!(article["total"], 5);
    assert_eq!(article["scanStatus"], "ok");
    put(&db, &post("1", "Imposter", BASE, None), false);
    assert_eq!(
        comments(&s, json!({"id":"1"})).await["rootAuthorHandle"],
        "@Alice"
    );
    assert_eq!(
        error(&s, "list_comments", json!({"id":"999"})).await,
        "原帖不存在"
    );
    s.get("comments?id=999", 404).await;
    s.listener.stop().await;
}

#[tokio::test]
async fn x_comments_filters_sort_nulls_ties_directions_and_paging() {
    let s = TestServer::new().await;
    let _db = seed(&s);
    assert_eq!(
        ids(&comments(&s, json!({"id":"100"})).await),
        ["201", "202", "203", "205", "204"]
    );
    assert_eq!(
        ids(&comments(&s, json!({"id":"100","order":"desc"})).await),
        ["204", "205", "203", "202", "201"]
    );
    assert_eq!(
        ids(&comments(&s, json!({"id":"100","sort":"likes"})).await),
        ["205", "202", "201", "204", "203"]
    );
    assert_eq!(
        ids(&comments(&s, json!({"id":"100","sort":"likes","order":"asc"})).await),
        ["204", "205", "202", "201", "203"]
    );
    let own = comments(&s, json!({"id":"100","authorOnly":true})).await;
    assert_eq!(ids(&own), ["201", "203", "205"]);
    assert!(own["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["isRootAuthor"] == true));
    assert_eq!(
        ids(&comments(&s, json!({"id":"100","directOnly":true})).await),
        ["201", "203", "205", "204"]
    );
    assert_eq!(ids(&comments(&s,json!({"id":"100","authorOnly":true,"directOnly":true,"q":"配置","author":["@ALICE"],"minLikes":0})).await),["201","205"]);
    assert_eq!(
        comments(&s, json!({"id":"100","authorOnly":true,"author":"reader"})).await["total"],
        0
    );
    assert_eq!(
        comments(&s, json!({"id":"100","author":["作者 reader","other"]})).await["total"],
        2
    );
    assert_eq!(
        comments(&s, json!({"id":"100","q":" pAiN "})).await["total"],
        4
    );
    assert_eq!(
        comments(&s, json!({"id":"100","minLikes":0})).await["total"],
        4
    );
    let page = comments(&s, json!({"id":"100","sort":"likes","offset":1,"limit":2})).await;
    assert_eq!(ids(&page), ["202", "201"]);
    assert_eq!(page["total"], 5);
    assert_eq!(page["items"][0]["replyingTo"], "@Alice");
    assert_eq!(page["items"][0]["parentId"], "201");
    assert_eq!(page["items"][0]["metrics"]["likes"], "5");
    assert_eq!(
        comments(&s, json!({"id":"100","offset":50})).await["items"],
        json!([])
    );
    assert_eq!(
        comments(&s, json!({"id":"100","q":"   ","author":" , @@ "})).await["total"],
        5
    );
    s.listener.stop().await;
}

#[tokio::test]
async fn x_new_reads_reject_invalid_parameters_unknown_fields_and_writes() {
    let s = TestServer::new().await;
    let _db = seed(&s);
    for (query, args) in [
        ("limit=0", json!({"limit":0})),
        ("limit=101", json!({"limit":101})),
        ("offset=-1", json!({"offset":-1})),
        ("unexpected=1", json!({"unexpected":1})),
        ("sort=bad", json!({"sort":"bad"})),
        ("order=up", json!({"order":"up"})),
        ("from=2&to=1", json!({"from":2,"to":1})),
        ("from=bad", json!({"from":"bad"})),
        ("minLikes=-1", json!({"minLikes":-1})),
        ("limit=1.5", json!({"limit":1.5})),
        ("hasQuote=notbool", json!({"hasQuote":"notbool"})),
    ] {
        s.get(&format!("short-posts?{query}"), 400).await;
        error(&s, "list_short_posts", args).await;
    }
    for (query, args) in [
        ("limit=0", json!({"limit":0})),
        ("limit=101", json!({"limit":101})),
        ("offset=-1", json!({"offset":-1})),
        ("unknown=x", json!({"unknown":"x"})),
        ("minLikes=-1", json!({"minLikes":-1})),
        ("sort=views", json!({"sort":"views"})),
        ("order=bad", json!({"order":"bad"})),
    ] {
        s.get(&format!("comments?id=100&{query}"), 400).await;
        let mut args = args;
        args["id"] = json!("100");
        error(&s, "list_comments", args).await;
    }
    for id in ["", "x", "-1", "1.5", "１"] {
        for name in ["get_short_post", "list_comments"] {
            error(&s, name, json!({"id":id})).await;
        }
        error(&s, "get_short_post_image", json!({"id":id,"position":0})).await;
    }
    for path in [
        "short-posts/x",
        "short-posts/-1",
        "comments?id=x",
        "comments?id=",
        "comments",
    ] {
        s.get(path, 400).await;
    }
    for position in [json!(-1), json!(1.5), json!("a")] {
        error(
            &s,
            "get_short_post_image",
            json!({"id":"100","position":position}),
        )
        .await;
    }
    for path in [
        "short-posts/100/images/-1",
        "short-posts/100/images/1.5",
        "short-posts/100/images/a",
        "short-posts/100?unknown=1",
        "short-posts/100/images/0?unknown=1",
    ] {
        s.get(path, 400).await;
    }
    error(&s, "get_short_post", json!({"id":"100","depth":1})).await;
    error(
        &s,
        "get_short_post_image",
        json!({"id":"100","position":0,"depth":1}),
    )
    .await;
    for path in [
        "/api/v1/short-posts",
        "/api/v1/short-posts/100",
        "/api/v1/short-posts/100/images/0",
        "/api/v1/comments?id=100",
    ] {
        check(s.client.get(s.url(path)), 401).await;
        for method in [
            reqwest::Method::POST,
            reqwest::Method::PUT,
            reqwest::Method::DELETE,
        ] {
            check(
                s.client
                    .request(method.clone(), s.url(path))
                    .bearer_auth(TOKEN),
                405,
            )
            .await;
        }
    }
    s.listener.stop().await;
}

#[tokio::test]
async fn x_image_limit_is_inclusive_and_read_queries_never_initialize_a_library() {
    use social_model::models::api::{AuthorQuery, CommentQuery, ShortPostQuery};
    use social_service::services::{
        archive::{article_service, ArticleService},
        replies,
        short_post::{short_post_service, ShortPostService},
    };
    let s = TestServer::new().await;
    let db = seed(&s);
    image_fixture(&s, &db);
    let file = fs::OpenOptions::new()
        .write(true)
        .open(s._dir.path().join("采集数据/X短文/100/media-token2.gif"))
        .unwrap();
    file.set_len(16 * 1024 * 1024).unwrap();
    assert_eq!(
        short_post_service()
            .short_post_image(s._dir.path(), "100", 2)
            .unwrap()
            .bytes
            .len(),
        16 * 1024 * 1024
    );
    file.set_len(16 * 1024 * 1024 + 1).unwrap();
    assert!(short_post_service()
        .short_post_image(s._dir.path(), "100", 2)
        .is_err());
    let missing = s._dir.path().join("nonexistent-library");
    assert!(short_post_service()
        .query_short_posts(&missing, ShortPostQuery::default())
        .is_err());
    assert!(short_post_service()
        .short_post_detail(&missing, "100")
        .is_err());
    assert!(short_post_service()
        .short_post_image(&missing, "100", 0)
        .is_err());
    assert!(replies::query_comments(
        &missing,
        CommentQuery {
            id: "100".into(),
            ..Default::default()
        }
    )
    .is_err());
    assert!(article_service()
        .authors(&missing, AuthorQuery::default())
        .is_err());
    assert!(!missing.exists());
    for field in [
        "minViews",
        "minLikes",
        "minBookmarks",
        "minReplies",
        "minReposts",
        "minQuotes",
    ] {
        let mut args = json!({});
        args[field] = json!(-1);
        error(&s, "list_short_posts", args).await;
        s.get(&format!("short-posts?{field}=-1"), 400).await;
    }
    s.listener.stop().await;
}

#[tokio::test]
async fn x_reads_do_not_mutate_database_and_tools_advertise_exact_new_fields() {
    let s = TestServer::new().await;
    let db = seed(&s);
    image_fixture(&s, &db);
    let before = fs::read(s._dir.path().join("library.sqlite")).unwrap();
    let tools = s.rpc("tools/list", json!({})).await;
    let tools = tools["tools"].as_array().unwrap();
    for name in [
        "list_short_posts",
        "get_short_post",
        "get_short_post_image",
        "list_comments",
    ] {
        let schema = &tools.iter().find(|t| t["name"] == name).unwrap()["inputSchema"];
        assert_eq!(schema["additionalProperties"], false);
    }
    list(&s, json!({})).await;
    comments(&s, json!({"id":"100"})).await;
    s.get("authors?onlyWithContent=true", 200).await;
    s.get("short-posts/100", 200).await;
    let r = s
        .rpc(
            "tools/call",
            tool_args("get_short_post_image", json!({"id":"100","position":0})),
        )
        .await;
    assert_eq!(r["isError"], false);
    assert_eq!(
        fs::read(s._dir.path().join("library.sqlite")).unwrap(),
        before
    );
    let short_schema = &tools
        .iter()
        .find(|t| t["name"] == "list_short_posts")
        .unwrap()["inputSchema"]["properties"];
    assert_eq!(short_schema.as_object().unwrap().len(), 17);
    assert_eq!(short_schema["sort"]["enum"].as_array().unwrap().len(), 8);
    s.listener.stop().await;
}
