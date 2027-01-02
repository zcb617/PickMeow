use super::{
    account, archive, assert_business_error, db, invoke, invoke_json, json, test, DataRoot,
    InvokeResponseBody, Value, WebviewWindowBuilder,
};
use crate::commands::contracts::{
    collection::CollectionProgress, AuthorProgressDto, RepairProgressDto,
};
use crate::models::archive::{AuthorProgress, RepairProgress};
use social_service::services::archive::{article_service, ArticleService};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    sync::mpsc,
    thread,
};
use tauri::Manager;

#[test]
fn ipc_collect_content_browser_wait_has_a_distinct_progress_event() {
    use crate::models::collection::Progress;
    for waiting in [true, false] {
        let event = CollectionProgress::try_from(Progress::BrowserWaiting { waiting }).unwrap();
        assert_eq!(
            serde_json::to_value(event).unwrap(),
            json!({"type":"browserWaiting","waiting":waiting})
        );
    }
}

#[test]
fn ipc_collect_content_author_sends_progress_and_honors_stop() {
    let _serial = archive::JOB_TEST.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let id = account::follow(data, "https://x.com/ipcsample", "示例", "").unwrap();
    let (tx, rx) = mpsc::channel();
    let app = crate::mock_ipc()
        .manage(DataRoot(data.to_owned()))
        .manage(archive::Batch::default())
        .channel_interceptor(move |webview, callback, index, body| {
            let InvokeResponseBody::Json(raw) = body else {
                panic!("expected JSON")
            };
            tx.send((
                callback.0,
                index,
                serde_json::from_str::<Value>(raw).unwrap(),
            ))
            .unwrap();
            if callback.0 == 43 {
                let view = webview.get_webview_window("main").unwrap();
                invoke(&view, "stop_author", json!({})).unwrap();
            }
            true
        })
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |command, args| invoke_json(&view, command, args);
    let request = json!({"mode":"authors","platform":"x","content":["Articles"],"author":"ipcsample","articleMinutes":null,"postMinutes":0});
    let db = db::open(data).unwrap();
    db.execute(
        "INSERT INTO account_sync VALUES (?1,'article',1,9007199254740991,2,'previous')",
        [id],
    )
    .unwrap();
    let cursor = || {
        db.query_row(
            "SELECT initial_from_ms,through_ms,last_attempt_ms,last_error FROM account_sync WHERE account_id=?1 AND content_type='article'",
            [id],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?)),
        ).unwrap()
    };
    let before = cursor();
    assert!(call("collect_content", json!({"request":request})).is_err());
    assert!(call("stop_author", json!({})).unwrap().is_null());
    let listener = archive::mock_browser(data).unwrap();
    let server = thread::spawn(move || {
        archive::serve_tab(
            &listener,
            "https://x.com/ipcsample/articles",
            json!({"rows":[],"unverified":0,"empty":true,"loading":false,"y":0}),
        )
    });
    let result = call(
        "collect_content",
        json!({"request":request,"progress":"__CHANNEL__:42"}),
    )
    .unwrap();
    let report = &result["articles"]["report"];
    assert_eq!(result["articles"]["type"], "author");
    server.join().unwrap();
    assert_eq!(
        *report,
        json!({"from":report["from"],"to":report["to"],"oldest":null,"found":0,"added":0,
        "noArticleTab":false,"existing":0,"skipped":0,"failed":0,"items":[],"partial":0,"missing_items":0,"first":null,"incomplete":null})
    );
    assert_eq!(
        report["to"].as_i64().unwrap() - report["from"].as_i64().unwrap(),
        60 * 60_000
    );
    assert_eq!(cursor(), before);
    assert_eq!(
        rx.try_recv().unwrap(),
        (
            42,
            0,
            json!({"type":"author","progress":{"phase":"scan","found":0,"done":0}})
        )
    );
    assert_eq!(
        rx.try_recv().unwrap(),
        (
            42,
            1,
            json!({"type":"author","progress":{"phase":"collect","found":0,"done":0}})
        )
    );

    assert_eq!(
        rx.try_recv().unwrap(),
        (
            42,
            2,
            json!({"type":"authorFinished","ended":result["articles"]["ended"]})
        )
    );
    let listener = archive::mock_browser(data).unwrap();
    let server = thread::spawn(move || {
        archive::serve_tab(
            &listener,
            "https://x.com/ipcsample/articles",
            json!({"waiting":true}),
        )
    });
    let result = call(
        "collect_content",
        json!({"request":request,"progress":"__CHANNEL__:43"}),
    )
    .unwrap();
    assert_eq!(
        result["articles"],
        json!({"type":"failed","message":"已停止检查专栏，已入库的文章保留"})
    );
    server.join().unwrap();
    assert_eq!(
        rx.try_recv().unwrap(),
        (
            43,
            0,
            json!({"type":"author","progress":{"phase":"scan","found":0,"done":0}})
        )
    );
    let (channel, index, finished) = rx.try_recv().unwrap();
    assert_eq!((channel, index), (43, 1));
    assert_eq!(finished["type"], "authorFinished");
    assert!(finished["ended"].is_i64());
    assert!(rx.try_recv().is_err());
    assert_eq!(cursor(), before);
}

#[test]
fn ipc_collect_batch_binds_optional_source_and_closed_control() {
    let _serial = archive::JOB_TEST.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    assert!(account::list(dir.path()).unwrap().is_empty());
    let app = crate::mock_ipc()
        .manage(DataRoot(dir.path().to_owned()))
        .manage(archive::Batch::default())
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    for action in ["continue", "pause", "stop"] {
        assert!(
            invoke_json(&view, "control_batch", json!({"action":action}))
                .unwrap()
                .is_null()
        );
    }
    assert!(invoke(&view, "control_batch", json!({"action":"Continue"})).is_err());
    for args in [json!({"retry":false}), json!({"retry":false,"source":null})] {
        assert_business_error(
            invoke(&view, "collect_batch", args).unwrap_err(),
            "请先在关注管理中启用 X 作者采集",
        );
    }
    // A well-typed, missing run ID must reach the history lookup without starting a batch.
    std::fs::write(dir.path().join("browser.json"), "{").unwrap();
    assert_business_error(
        invoke(&view, "collect_batch", json!({"retry":true,"source":7})).unwrap_err(),
        "找不到原采集任务",
    );
    let history = invoke_json(&view, "batch_history", json!({})).unwrap();
    assert_eq!(history["records"], json!([]));
    assert!(!dir.path().join("采集数据").exists());
    for source in [json!(9_007_199_254_740_992_i64), json!(1.5), json!("7")] {
        let error = invoke(
            &view,
            "collect_batch",
            json!({"retry":true,"source":source}),
        )
        .unwrap_err();
        assert!(
            error.as_str().unwrap().contains("invalid args `source`"),
            "{error}"
        );
    }
}

#[test]
fn ipc_collect_content_link_and_repair_channels_keep_results_and_order() {
    let _serial = archive::JOB_TEST.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    account::follow(data, "https://x.com/ipcsample", "示例", "").unwrap();
    let lookup = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = lookup.local_addr().unwrap().port().try_into().unwrap();
    let (tx, rx) = mpsc::channel();
    let app = crate::mock_ipc()
        .manage(DataRoot(data.to_owned()))
        .manage(archive::Batch::default())
        .manage(crate::services::collection::CollectionSource::with_loopback_fixture(port))
        .channel_interceptor(move |_, callback, index, body| {
            let InvokeResponseBody::Json(raw) = body else {
                panic!("expected JSON")
            };
            tx.send((
                callback.0,
                index,
                serde_json::from_str::<Value>(raw).unwrap(),
            ))
            .unwrap();
            true
        })
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |command, args| invoke_json(&view, command, args);
    for (command, id) in [
        ("repair_media", json!("23")),
        ("repair_batch_media", json!(7)),
    ] {
        let error = call(command, json!({"id":id})).unwrap_err();
        assert!(
            error.as_str().unwrap().contains("invalid args `progress`"),
            "{error}"
        );
    }
    assert!(call(
        "repair_batch_media",
        json!({"id":9_007_199_254_740_992_i64,"progress":"__CHANNEL__:44"})
    )
    .is_err());
    let link = |url| json!({"request":{"mode":"link","url":url},"progress":"__CHANNEL__:45"});
    assert!(call(
        "collect_content",
        link("https://x.com/unfollowed/status/23")
    )
    .is_err());
    let url = "https://x.com/ipcsample/status/23";
    let lookup_worker = thread::spawn(move || {
        for (id, article) in [("23", true), ("23", true), ("24", false)] {
            let (mut socket, _) = lookup.accept().unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with(&format!("GET /2/status/{id} ")));
            while !line.is_empty() && line != "\r\n" {
                line.clear();
                reader.read_line(&mut line).unwrap();
            }
            let status_url = format!("https://x.com/ipcsample/status/{id}");
            let marker = article.then(|| json!({"id":"99"}));
            let body = json!({"code":200,"status":{
                "type":"status","provider":"twitter","id":id,"url":status_url,
                "text":"标题或短文","created_timestamp":1_795_000_000,"article":marker,
                "author":{"screen_name":"ipcsample","name":"示例"}
            }})
            .to_string();
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let initial = json!({"url":url,"published":"2026-11-11T05:17:19Z","title":"示例正文","complete":true,
        "body":"开头","blocks":[{"type":"text","text":"开头"},{"type":"image","url":""}],"links":[],"metrics":{}});
    let mut repair = initial.clone();
    repair["blocks"][1]["url"] = json!("https://pbs.twimg.com/media/NEW?format=jpg&name=small");
    repair["download"] = json!({"data":"/9j/2Q=="});
    let listener = archive::mock_browser(data).unwrap();
    let server = thread::spawn(move || archive::serve_tab(&listener, url, initial));
    let result = call("collect_content", link(url)).unwrap();
    server.join().unwrap();
    assert_eq!(result["warnings"].as_array().unwrap().len(), 1);
    assert_eq!(
        result,
        json!({"mode":"link","content":"Articles","id":"23","existing":false,"warnings":result["warnings"]})
    );
    assert_eq!(
        call("collect_content", link(url)).unwrap()["existing"],
        true
    );
    let crate::models::schedule::CollectionSettings {
        settings, mut plan, ..
    } = crate::services::schedule::configuration(data).unwrap();
    plan.post.collector = social_model::models::schedule::PostCollector::XBrowser;
    crate::services::schedule::save(data, settings, plan).unwrap();
    let short = call("collect_content", link("https://x.com/ipcsample/status/24")).unwrap();
    assert_eq!(
        short,
        json!({"mode":"link","content":"post","id":"24","existing":false,"warnings":[]})
    );
    lookup_worker.join().unwrap();
    let posts = call("list_short_posts", json!({})).unwrap();
    assert_eq!(posts.as_array().unwrap().len(), 1);
    assert_eq!(posts[0]["id"], "24");

    let db = db::open(data).unwrap();
    db.execute_batch("INSERT INTO batch_runs(id,snapshot,state,ended_ms) VALUES(7,'{}','finished',30);
        INSERT INTO batch_attempts(run_id,sequence,detail,screenshots,media_indexed) VALUES(7,1,'{}','[]',1);
        INSERT INTO batch_media(run_id,sequence,article_id,remaining) VALUES(7,1,'23',1);").unwrap();
    let listener = archive::mock_browser(data).unwrap();
    let server = thread::spawn(move || archive::serve_tab(&listener, url, repair));
    let args = json!({"id":7,"progress":"__CHANNEL__:44"});
    assert_eq!(
        call("repair_batch_media", args.clone()).unwrap(),
        json!({"planned":1,"saved":1,"issues":[]})
    );
    server.join().unwrap();
    for (index, event) in [
        json!({"phase":"connecting"}),
        json!({"phase":"verifying"}),
        json!({"phase":"downloading","done":0,"total":1,"failed":0,"item":"图片/001"}),
        json!({"phase":"saving","downloaded":1,"total":1}),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            rx.try_recv().unwrap(),
            (
                44,
                index,
                json!({"planned":1,"saved":0,"index":1,"articles":1,"title":"示例正文","progress":event})
            )
        );
    }
    assert_eq!(
        call("repair_batch_media", args).unwrap(),
        json!({"planned":0,"saved":0,"issues":[]})
    );
    assert_eq!(
        call(
            "repair_media",
            json!({"id":"23","progress":"__CHANNEL__:44"})
        )
        .unwrap(),
        json!({"saved":0,"remaining":[]})
    );
    assert!(rx.try_recv().is_err());
}

#[test]
fn ipc_progress_rejects_invalid_labels_and_unsafe_counts() {
    assert!(AuthorProgressDto::try_from(AuthorProgress {
        phase: "unknown",
        found: 1,
        done: 0
    })
    .is_err());
    if let Ok(too_large) = usize::try_from(1_u64 << 53) {
        assert!(AuthorProgressDto::try_from(AuthorProgress {
            phase: "scan",
            found: too_large,
            done: 0
        })
        .is_err());
        assert!(RepairProgressDto::try_from(RepairProgress::Saving {
            downloaded: too_large,
            total: too_large
        })
        .is_err());
    }
}

#[test]
fn ipc_collect_content_separates_mixed_results_and_ignores_invalid_schedule() {
    let _serial = archive::JOB_TEST.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let account_id = account::follow(data, "https://x.com/ipcsample", "示例", "").unwrap();
    let listener = archive::mock_browser(data).unwrap();
    // Bad timer payload must not block manual long-form; a live short task must
    // not stop the selected long-form branch or get interrupted by this request.
    let path = data.join("browser.json");
    let valid_config = std::fs::read(&path).unwrap();
    let mut config: Value = serde_json::from_slice(&valid_config).unwrap();
    config["schedule"] = json!({"scope": "invalid"});
    std::fs::write(&path, config.to_string()).unwrap();
    let short_task = crate::services::short_post::prepare(data, 100, 200)
        .unwrap()
        .unwrap();
    let (tx, rx) = mpsc::channel();
    let app = crate::mock_ipc()
        .manage(DataRoot(data.to_owned()))
        .manage(archive::Batch::default())
        .channel_interceptor(move |_webview, callback, index, body| {
            let InvokeResponseBody::Json(raw) = body else {
                panic!("expected JSON")
            };
            tx.send((
                callback.0,
                index,
                serde_json::from_str::<Value>(raw).unwrap(),
            ))
            .unwrap();
            true
        })
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |request| {
        invoke_json(
            &view,
            "collect_content",
            json!({"request":request,"progress":"__CHANNEL__:44"}),
        )
    };
    for request in [
        json!({"mode":"link","url":"https://x.com/ipcsample/status/707","content":["post"]}),
        json!({"mode":"authors","platform":"youtube","content":["post"]}),
        json!({"mode":"authors","platform":"x","content":null}),
        json!({"mode":"authors","platform":"x","content":["post"],"author":[null]}),
        json!({"mode":"authors","platform":"x","content":["post"],"postMinutes":1.5}),
        json!({"mode":"authors","platform":"x","content":["post"],"postMinutes":-1}),
        json!({"mode":"authors","platform":"x","content":["post"],"postMinutes":4294967296_u64}),
        json!({"mode":"authors","platform":"x","content":["post"],"post_minutes":1}),
    ] {
        assert!(call(request)
            .unwrap_err()
            .as_str()
            .unwrap()
            .contains("invalid args `request`"));
    }
    assert_business_error(
        call(json!({"mode":"authors","platform":"x","content":[],"author":null})).unwrap_err(),
        "请至少选择一种采集范围",
    );
    assert_business_error(
        call(
            json!({"mode":"authors","platform":"x","content":["post","Articles"],"postMinutes":0}),
        )
        .unwrap_err(),
        "采集时长必须为正整数",
    );
    assert!(article_service()
        .history_list(data)
        .unwrap()
        .operations
        .is_empty());
    assert_business_error(
        call(json!({"mode":"authors","platform":"x","content":["post","Articles"],"author":[]}))
            .unwrap_err(),
        "请至少指定一位作者",
    );
    assert_business_error(
        call(json!({"mode":"link","url":"https://example.com/ipcsample/status/707"})).unwrap_err(),
        "不是 X 原帖地址",
    );
    account::set_collection_enabled(data, account_id, false).unwrap();
    assert_business_error(
        call(json!({"mode":"link","url":"https://x.com/ipcsample/status/707"})).unwrap_err(),
        "该作者已暂停采集",
    );
    account::set_collection_enabled(data, account_id, true).unwrap();
    let server = thread::spawn(move || {
        archive::serve_tab(
            &listener,
            "https://x.com/ipcsample/articles",
            json!({"rows":[],"unverified":0,"empty":true,"loading":false,"y":0}),
        )
    });
    let result = call(json!({"mode":"authors","platform":"x","content":["post","Articles","Articles"],"articleMinutes":4294967295_u32,"author":["IPCSAMPLE","ipcsample"]})).unwrap();
    server.join().unwrap();
    assert_eq!(result["mode"], "authors");
    assert_eq!(result["articles"]["type"], "author");
    let report = &result["articles"]["report"];
    assert_eq!(report["found"], 0);
    assert_eq!(
        report["to"].as_i64().unwrap() - report["from"].as_i64().unwrap(),
        i64::from(u32::MAX) * 60_000
    );
    assert_eq!(
        result["posts"],
        json!({"type":"failed","message":"无法读取短文采集配置，请检查采集配置"})
    );
    std::fs::write(path, valid_config).unwrap();
    let busy = call(json!({"mode":"authors","platform":"x","content":["post"]})).unwrap();
    assert_eq!(
        busy["posts"],
        json!({"type":"failed","message":"已有短文采集任务正在进行"})
    );
    assert_eq!(
        rx.try_recv().unwrap(),
        (
            44,
            0,
            json!({"type":"author","progress":{"phase":"scan","found":0,"done":0}})
        )
    );
    assert_eq!(
        rx.try_recv().unwrap(),
        (
            44,
            1,
            json!({"type":"author","progress":{"phase":"collect","found":0,"done":0}})
        )
    );
    assert_eq!(
        rx.try_recv().unwrap(),
        (
            44,
            2,
            json!({"type":"authorFinished","ended":result["articles"]["ended"]})
        )
    );
    assert!(rx.try_recv().is_err());
    let short = invoke_json(&view, "short_post_history", json!({"latestOnly":false})).unwrap();
    assert_eq!(short.as_array().unwrap().len(), 1);
    assert_eq!(short[0]["trigger"], "scheduled");
    assert_eq!(short[0]["status"], "running");
    assert_eq!(short[0]["postId"], Value::Null);
    drop(short_task);
}
