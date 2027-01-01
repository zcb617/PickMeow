use super::{
    assert_business_error, invoke, invoke_json, json, test, DataRoot, InvokeResponseBody, Value,
    WebviewWindowBuilder,
};
use crate::{commands::ImportFolderSelection, db, services::archive};
use social_service::services::archive::{article_service, ArticleService};
use std::{fs, path::PathBuf, sync::mpsc};

#[test]
fn ipc_library_json_and_raw_images_preserve_wire_contract() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().canonicalize().unwrap();
    let app = crate::mock_ipc()
        .manage(DataRoot(data.clone()))
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |command, args| invoke_json(&view, command, args);
    assert_eq!(call("list_articles", json!({})).unwrap(), json!([]));
    assert_eq!(
        call("search_articles", json!({"query":"测试"})).unwrap(),
        json!([])
    );
    assert!(call("search_articles", json!({"text":"测试"})).is_err());
    assert!(call("get_article", json!({"id":7})).is_err());
    let image_dir = data.join("归档");
    fs::create_dir(&image_dir).unwrap();
    let jpg = b"\xff\xd8\xff\xd9";
    fs::write(image_dir.join("body.jpg"), jpg).unwrap();
    let db = db::open(&data).unwrap();
    let url = "https://x.com/example/status/7";
    db.execute("INSERT INTO articles(article_id,source_url,author_handle,author_name,title,body,content_state,archive_root,relative_dir)
        VALUES('7',?1,'@example','示例','测试标题','仅用于搜索的测试正文','full',?2,'归档')", [url, data.to_str().unwrap()]).unwrap();
    db.execute_batch("INSERT INTO blocks(article_id,position,kind,text_content) VALUES('7',0,'text','测试正文');
        INSERT INTO blocks(article_id,position,kind,relative_file,source_url) VALUES('7',1,'image','body.jpg','https://invalid.example/internal');
        INSERT INTO blocks(article_id,position,kind,missing_reason) VALUES('7',2,'video','未保存');
        INSERT INTO metric_snapshots(article_id,collected_ms,collected_raw,views,likes,bookmarks,replies,reposts,metrics_raw)
        VALUES('7',11,'时间',0,NULL,2,3,4,'{}');").unwrap();
    let args = json!({"id":"7"});
    let expected_row = json!({"id":"7","author":"示例","handle":"@example","title":"测试标题","published":null,
        "state":"full","missing":1,"managed":false,"views":0,"likes":null,"bookmarks":2,"replies":3,"reposts":4,"favorite":false});
    assert_eq!(
        call("list_articles", json!({})).unwrap(),
        json!([expected_row])
    );
    let expected_detail = json!({"id":"7","url":url,"handle":"@example","author":"示例","title":"测试标题","excerpt":null,
        "state":"full","published_ms":null,"published":null,"blocks":[{"kind":"text","text":"测试正文","missing":null},
        {"kind":"image","text":null,"missing":null},{"kind":"video","text":null,"missing":"未保存"}]});
    assert_eq!(call("get_article", args.clone()).unwrap(), expected_detail);
    assert_eq!(
        call("search_articles", json!({"query":"测试"})).unwrap(),
        json!([{"id":"7","rank":1,"snippet":null,"title":[[0,2]],"author":[],"handle":[]}])
    );
    assert_eq!(
        call("search_articles", json!({"query":"搜索"})).unwrap(),
        json!([{"id":"7","rank":3,"snippet":{"field":"body","before":"仅用于","matched":"搜索","after":"的测试正文"},
            "title":[],"author":[],"handle":[]}])
    );
    for _ in 0..2 {
        assert!(call("set_favorite", json!({"id":"7","enabled":true}))
            .unwrap()
            .is_null());
    }
    assert_eq!(
        call("list_articles", json!({})).unwrap()[0]["favorite"],
        true
    );
    assert_eq!(
        call("open_source", json!({"id":"999"})).unwrap_err()["code"],
        500
    );

    assert!(
        matches!(invoke(&view,"get_cover",args.clone()), Ok(InvokeResponseBody::Raw(bytes)) if bytes.is_empty())
    );
    fs::write(image_dir.join("cover.jpg"), jpg).unwrap();
    fs::write(
        image_dir.join("原始数据.json"),
        json!({"url":url,"cover":"cover.jpg"}).to_string(),
    )
    .unwrap();
    for (cmd, input) in [
        ("get_cover", args.clone()),
        ("get_media", json!({"id":"7","position":1})),
    ] {
        assert!(
            matches!(invoke(&view,cmd,input), Ok(InvokeResponseBody::Raw(bytes)) if bytes==jpg)
        );
    }
    assert!(invoke(&view, "get_cover", json!({"id":"999"})).is_err());
    assert!(invoke(&view, "get_media", json!({"id":"7","position":0})).is_err());
    for position in [json!(1.5), json!("1"), json!(9_007_199_254_740_992_i64)] {
        let err = invoke(&view, "get_media", json!({"id":"7","position":position})).unwrap_err();
        assert!(
            err.as_str().unwrap().contains("invalid args `position`"),
            "{err}"
        );
    }

    let set_video_source = |source| {
        db.execute(
            "UPDATE blocks SET source_url=?1 WHERE article_id='7' AND position=2",
            [source],
        )
        .unwrap();
        call("get_article", args.clone()).unwrap()["blocks"][2].clone()
    };
    for invalid in [
        "http://video.twimg.com/video.mp4",
        "https://video.twimg.com.example.com/video.mp4",
        "https://video.twimg.com:444/video.mp4",
        "https://name:secret@video.twimg.com/video.mp4",
        "https://@video.twimg.com/video.mp4",
        "https:///video.twimg.com/video.mp4",
        "https:video.twimg.com/video.mp4",
        "https://video.twimg.com/video.mp4#private",
        "https://video.twimg.com/video.m3u8",
        "https://video.twimg.com\\video.mp4",
        "blob:https://video.twimg.com/video.mp4",
    ] {
        assert_eq!(set_video_source(invalid), expected_detail["blocks"][2]);
    }
    let official = "https://video.twimg.com/video.mp4?token=private&tag=2";
    let online = set_video_source(official);
    assert_eq!(
        online,
        json!({"kind":"video","text":null,"missing":"未保存","onlineVideoUrl":"https://video.twimg.com/video.mp4"})
    );
    fs::write(image_dir.join("video.mp4"), b"\0\0\0\x18ftypisom").unwrap();
    db.execute("UPDATE blocks SET relative_file='video.mp4',missing_reason=NULL WHERE article_id='7' AND position=2", []).unwrap();
    assert_eq!(
        set_video_source(official),
        json!({"kind":"video","text":null,"missing":null})
    );
    fs::remove_file(image_dir.join("video.mp4")).unwrap();
    assert_eq!(
        set_video_source(official),
        json!({"kind":"video","text":null,"missing":"找不到对应的本地视频","onlineVideoUrl":"https://video.twimg.com/video.mp4"})
    );

    const MAX: i64 = (1 << 53) - 1;
    db.execute("UPDATE articles SET published_ms=?1", [-MAX])
        .unwrap();
    assert_eq!(
        call("get_article", args.clone()).unwrap()["published_ms"],
        -MAX
    );
    db.execute("UPDATE articles SET published_ms=?1", [-MAX - 1])
        .unwrap();
    assert_business_error(
        call("get_article", args).unwrap_err(),
        "数值超出前端安全整数范围",
    );
}

#[test]
fn ipc_archive_video_grants_scoped_ranges_and_rejects_unavailable_media() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let data = root.join("data");
    let archive = root.join("归档");
    let article = archive.join("作者/文章");
    fs::create_dir_all(&article).unwrap();
    let old = b"\0\0\0\x18ftypisom\0\0\0\0isommp42\0old\xff";
    let current = b"\0\0\0\x18ftypisom\0\0\0\0isommp42\0new\xff";
    fs::write(article.join("old.mp4"), old).unwrap();
    fs::write(article.join("current.mp4"), current).unwrap();
    fs::write(article.join("body.jpg"), b"\xff\xd8\xff\xd9").unwrap();
    fs::write(
        article.join("原始数据.json"),
        json!({"kind":"article", "url":"https://x.com/example/status/7", "title":"测试文章",
            "blocks":[{"type":"text","text":"测试正文"},{"type":"video","file":"old.mp4"},
                {"type":"image","file":"body.jpg"},{"type":"video","file":"missing.mp4"}]})
        .to_string(),
    )
    .unwrap();
    assert_eq!(
        article_service()
            .run(&data, &archive, |_| {})
            .unwrap()
            .counts
            .added,
        1
    );
    db::open(&data)
        .unwrap()
        .execute(
            "UPDATE blocks SET relative_file='current.mp4' WHERE article_id='7' AND position=1",
            [],
        )
        .unwrap();

    let app = crate::mock_ipc()
        .manage(DataRoot(data))
        .manage(tauri::async_runtime::block_on(social_api::ArticleVideoServer::start()).unwrap())
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let version = invoke_json(&view, "article_versions", json!({"id":"7"})).unwrap()[0]
        ["versionId"]
        .as_i64()
        .unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let start = |args| invoke_json(&view, "start_article_video", args).unwrap();
    let close = |grant: &Value| {
        let args = json!({"playbackId":grant["playbackId"]});
        assert_eq!(
            invoke_json(&view, "stop_article_video", args.clone()).unwrap(),
            Value::Null
        );
        assert_eq!(
            invoke_json(&view, "stop_article_video", args).unwrap(),
            Value::Null
        );
    };
    let head = |grant: &Value| {
        tauri::async_runtime::block_on(async {
            client
                .head(grant["url"].as_str().unwrap())
                .send()
                .await
                .unwrap()
        })
    };
    let mut previous = Value::Null;
    for (args, expected) in [
        (json!({"id":"7", "position":1}), current),
        (json!({"id":"7", "versionId":null, "position":1}), current),
        (json!({"id":"7", "versionId":version, "position":1}), old),
    ] {
        let grant = start(args);
        let id = grant["playbackId"].as_str().unwrap();
        let url: url::Url = grant["url"].as_str().unwrap().parse().unwrap();
        assert_eq!(grant, json!({"playbackId":id, "url":url.as_str()}));
        assert_ne!(grant, previous);
        assert_eq!(id.len(), 43);
        assert_eq!(url.host_str(), Some("127.0.0.1"));
        assert_ne!(url.port(), None);
        assert_eq!(url.path(), format!("/article-video/{id}"));
        let bytes = tauri::async_runtime::block_on(async {
            let response = client
                .get(url)
                .header("Range", "bytes=-5")
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 206);
            response.bytes().await.unwrap()
        });
        assert_eq!(bytes.as_ref(), &expected[expected.len() - 5..]);
        close(&grant);
        assert_eq!(head(&grant).status(), 404);
        previous = grant;
    }
    assert!(
        matches!(invoke(&view, "get_article_video_poster", json!({"id":"7", "position":1})),
        Ok(InvokeResponseBody::Raw(bytes)) if bytes.is_empty())
    );

    // A recognized container header with no decodable video frame cannot be launched.
    assert_eq!(
        invoke_json(&view, "open_article_video", json!({"id":"7", "position":1})).unwrap_err()
            ["code"],
        500
    );

    let current_path = article.join("current.mp4");
    let file = fs::OpenOptions::new()
        .write(true)
        .open(&current_path)
        .unwrap();
    let len = 32 * 1024 * 1024 + 1;
    file.set_len(len).unwrap();
    let candidate = |position| json!({"id":"7", "versionId":null, "position":position});
    let grant = start(candidate(1));
    assert_eq!(head(&grant).headers()["content-length"], len.to_string());
    close(&grant);
    assert!(
        matches!(invoke(&view, "get_article_video_poster", candidate(1)),
        Ok(InvokeResponseBody::Raw(bytes)) if bytes.is_empty())
    );
    file.set_len(0).unwrap();
    for (args, expected) in [
        (candidate(1), "视频为空"),
        (candidate(2), "找不到对应的本地视频，或视频不可读取"),
        (candidate(3), "找不到对应的本地视频，或视频不可读取"),
        (
            json!({"id":"8", "versionId":version, "position":1}),
            "找不到对应的本地视频，或视频不可读取",
        ),
        (candidate(-1), "文章、版本或视频位置无效"),
        (
            json!({"path":current_path, "id":"7", "versionId":0, "position":1}),
            "文章、版本或视频位置无效",
        ),
    ] {
        assert_eq!(
            invoke(&view, "get_article_video_poster", args.clone()).unwrap_err(),
            expected
        );
        assert_business_error(
            invoke_json(&view, "start_article_video", args.clone()).unwrap_err(),
            expected,
        );
        assert_business_error(
            invoke_json(&view, "open_article_video", args).unwrap_err(),
            expected,
        );
    }
    for (args, field) in [
        (
            json!({"id":"7", "versionId":1.5, "position":1}),
            "versionId",
        ),
        (
            json!({"id":"7", "position":9_007_199_254_740_992_i64}),
            "position",
        ),
        (json!({"path":current_path}), "id"),
    ] {
        for command in [
            "start_article_video",
            "get_article_video_poster",
            "open_article_video",
        ] {
            let err = invoke(&view, command, args.clone()).unwrap_err();
            assert!(
                err.as_str()
                    .unwrap()
                    .contains(&format!("invalid args `{field}`")),
                "{err}"
            );
        }
    }
    fs::remove_file(current_path).unwrap();
    assert!(invoke(&view, "start_article_video", candidate(1)).is_err());
    let server = tauri::Manager::state::<social_api::ArticleVideoServer>(&app);
    tauri::async_runtime::block_on(server.shutdown());
}

#[test]
fn ipc_library_preserves_large_metrics_and_blank_search_rank() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let app = crate::mock_ipc()
        .manage(DataRoot(data.to_owned()))
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |command, args| invoke_json(&view, command, args).unwrap();
    let db = db::open(data).unwrap();
    db.execute_batch("INSERT INTO articles(article_id,source_url,author_handle,author_name,title,body,content_state,published_ms,archive_root,relative_dir) VALUES
        ('8','https://x.com/example/status/8','@example','示例','普通标题','测试正文','full',20,'归档','8'),
        ('7','https://x.com/example/status/7','@example','示例','测试标题','正文','full',10,'归档','7');
        INSERT INTO metric_snapshots(article_id,collected_ms,collected_raw,views,likes,bookmarks,replies,reposts,metrics_raw) VALUES
        ('7',11,'时间',0,9007199254740991,2,3,NULL,'{}'),
        ('8',21,'时间',9007199254740992,9007199254740993,9223372036854775807,9007199254740994,9007199254740995,'{}');").unwrap();
    let rows = call("list_articles", json!({}));
    let metrics = |row: &Value| {
        json!([
            row["id"],
            row["views"],
            row["likes"],
            row["bookmarks"],
            row["replies"],
            row["reposts"]
        ])
    };
    assert_eq!(
        rows.as_array()
            .unwrap()
            .iter()
            .map(metrics)
            .collect::<Vec<_>>(),
        [
            json!([
                "8",
                "9007199254740992",
                "9007199254740993",
                "9223372036854775807",
                "9007199254740994",
                "9007199254740995"
            ]),
            json!(["7", 0, 9_007_199_254_740_991_i64, 2, 3, null]),
        ]
    );

    // An empty query has no relevance score; all hits keep their original sentinel and order.
    let expected_order = article_service()
        .search(data, "")
        .unwrap()
        .into_iter()
        .map(|hit| hit.id)
        .collect::<Vec<_>>();
    let unranked = if usize::BITS > 53 {
        json!(usize::MAX.to_string())
    } else {
        json!(usize::MAX)
    };
    for query in ["", " \t　"] {
        let hits = call("search_articles", json!({"query":query}));
        assert_eq!(
            hits,
            json!(expected_order
                .iter()
                .map(|id| json!({"id":id,"rank":unranked,
            "snippet":null,"title":[],"author":[],"handle":[]}))
                .collect::<Vec<_>>())
        );
    }
    let ranked = call("search_articles", json!({"query":"测试"}));
    assert_eq!(ranked[0]["id"], "7");
    assert_eq!(ranked[0]["rank"], 1);
    assert_eq!(ranked[1]["id"], "8");
    assert_eq!(ranked[1]["rank"], 3);
}

#[test]
fn ipc_import_requires_channel_and_preserves_report_root_and_null() {
    let _serial = archive::JOB_TEST.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("library");
    let root = dir.path().join("X");
    let valid = root.join("作者/01摘录");
    let invalid = root.join("作者/02无原址");
    fs::create_dir_all(&valid).unwrap();
    fs::create_dir_all(&invalid).unwrap();
    fs::write(
        valid.join("采集摘录.md"),
        "原址：https://x.com/sample/status/42\n仅摘录",
    )
    .unwrap();
    fs::write(invalid.join("采集摘录.md"), "不含原址").unwrap();

    let (tx, rx) = mpsc::channel();
    let call = |selection: Option<PathBuf>, args: Value| {
        let tx = tx.clone();
        let app = crate::mock_ipc()
            .manage(DataRoot(data.clone()))
            .manage(ImportFolderSelection(selection))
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
        invoke_json(&view, "import_archive", args)
    };
    for args in [json!({}), json!({"progress":"not-a-channel"})] {
        let error = call(None, args).unwrap_err();
        assert!(
            error.as_str().unwrap().contains("progress")
                || error.as_str().unwrap().contains("invalid channel"),
            "{error}"
        );
    }
    let args = json!({"progress":"__CHANNEL__:42"});
    assert_eq!(call(None, args.clone()).unwrap(), Value::Null);
    assert!(!data.exists());
    assert!(rx.try_recv().is_err());

    let report = call(Some(root.clone()), args).unwrap();
    assert_eq!(
        report,
        json!({"root":root.canonicalize().unwrap().display().to_string(),
        "total":2,"added":1,"updated":0,"skipped":0,"failed":1,
        "issues":["作者/02无原址：采集摘录.md：缺少原址"]})
    );
    for (index, (added, failed)) in [(0, 0), (1, 0), (1, 1)].into_iter().enumerate() {
        assert_eq!(
            rx.try_recv().unwrap(),
            (
                42,
                index,
                json!({"total":2,"added":added,"updated":0,"skipped":0,"failed":failed})
            )
        );
    }
    assert!(rx.try_recv().is_err());
    let rows = article_service().list(&data).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, "42");
}

#[test]
fn ipc_article_versions_and_resync_preserve_wire_contract() {
    let _serial = archive::JOB_TEST.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().canonicalize().unwrap();
    let app = crate::mock_ipc()
        .manage(DataRoot(data.clone()))
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |command, args| invoke_json(&view, command, args);

    // Argument validation & missing article business errors.
    assert!(call("article_versions", json!({"articleId": "7"})).is_err());
    assert!(call("resync_article", json!({"id": 7})).is_err());
    assert!(call("get_article_version", json!({"id": "7", "versionId": "1"})).is_err());
    assert_business_error(
        call("article_versions", json!({"id": "404"})).unwrap_err(),
        "文章不存在",
    );
    assert_business_error(
        call("resync_article", json!({"id": "404"})).unwrap_err(),
        "文章不存在",
    );

    // Seed an initial external article with unknown pull time (no collected field).
    let ext = dir.path().join("external/X");
    let ext_dir = ext.join("示例/初版");
    fs::create_dir_all(ext_dir.join("图片")).unwrap();
    let jpg = b"\xff\xd8\xff\xd9";
    let gif = b"GIF89a\x01\x00\x01\x00\x00\x00";
    fs::write(ext_dir.join("cover.jpg"), jpg).unwrap();
    fs::write(ext_dir.join("图片/001.jpg"), jpg).unwrap();
    let url = "https://x.com/example/status/7";
    fs::write(
        ext_dir.join("原始数据.json"),
        json!({
            "kind": "article",
            "url": url,
            "title": "旧版标题",
            "body": "旧版正文\n后续文字",
            "complete": true,
            "cover": "cover.jpg",
            "blocks": [
                {"type":"text","text":"旧版正文","format":[{"kind":"tableHeader","runs":[
                    {"text":"旧版","bold":true,"link":"http://example.com/"},
                    {"text":"正文","link":"javascript:alert(1)"}]}]},
                {"type":"image","file":"图片/001.jpg","format":[{"kind":"divider","runs":[]}]},
                {"type":"text","text":"后续文字","format":{"kind":"paragraph","runs":[]}}
            ]
        })
        .to_string(),
    )
    .unwrap();
    assert_eq!(
        article_service()
            .run(&data, &ext, |_| {})
            .unwrap()
            .counts
            .added,
        1
    );

    let initial = call("article_versions", json!({"id": "7"})).unwrap();
    let v1_id = initial[0]["versionId"].as_i64().unwrap();
    assert_eq!(
        initial,
        json!([{
            "versionId": v1_id,
            "collectedMs": null,
            "isLatest": true,
            "state": "full",
            "missing": 0,
            "managed": false
        }])
    );

    let listener = archive::mock_browser(&data).unwrap();
    let server = std::thread::spawn(move || {
        archive::serve_tab(
            &listener,
            url,
            json!({
                "url": url,
                "published": "2026-11-11T05:17:19Z",
                "title": "新版标题",
                "complete": true,
                "body": "新版正文",
                "cover": "https://pbs.twimg.com/media/NEW_C?format=gif&name=small",
                "blocks": [
                    {"type":"text","text":"新版正文","format":[{"kind":"heading3","runs":[
                        {"text":"新版正文","italic":true}]},{"kind":"divider","runs":[]}]},
                    {"type": "image", "url": "https://pbs.twimg.com/media/NEW_I?format=gif&name=small"}
                ],
                "metrics": {},
                "links": [],
                "download": {"data": "R0lGODlhAQABAAAA"}
            }),
        );
    });
    let resynced = call("resync_article", json!({"id": "7"})).unwrap();
    server.join().unwrap();
    let v2_id = resynced["versionId"].as_i64().unwrap();
    let collected_ms = resynced["collectedMs"].as_i64().unwrap();
    assert_eq!(resynced["id"], "7");
    assert_eq!(resynced["missing"], json!([]));
    assert_eq!(resynced["restricted"], false);
    assert_eq!(resynced["article"]["title"], "新版标题");
    assert_eq!(
        resynced["article"]["blocks"][0],
        json!({
            "kind":"text","text":"新版正文","missing":null,"format":[
                {"kind":"heading3","runs":[{"text":"新版正文","bold":false,"italic":true,"strike":false,"code":false,"link":null}]},
                {"kind":"divider","runs":[]}]
        })
    );
    assert_eq!(
        call("get_article", json!({"id":"7"})).unwrap(),
        resynced["article"]
    );
    assert_eq!(
        call("get_article_version", json!({"id":"7","versionId":v2_id})).unwrap(),
        resynced["article"]
    );
    assert!(resynced["article"].get("relative").is_none());
    assert!(resynced["article"].get("root").is_none());
    assert_eq!(
        resynced["versions"],
        json!([
            {
                "versionId": v2_id,
                "collectedMs": collected_ms,
                "isLatest": true,
                "state": "full",
                "missing": 0,
                "managed": true
            },
            {
                "versionId": v1_id,
                "collectedMs": null,
                "isLatest": false,
                "state": "full",
                "missing": 0,
                "managed": false
            }
        ])
    );

    // Fetch version details and raw version cover/media bytes.
    let v1_article = call(
        "get_article_version",
        json!({"id": "7", "versionId": v1_id}),
    )
    .unwrap();
    assert_eq!(v1_article["title"], "旧版标题");
    assert_eq!(
        v1_article["blocks"],
        json!([
            {"kind":"text","text":"旧版正文","missing":null,"format":[{"kind":"tableHeader","runs":[
                {"text":"旧版","bold":true,"italic":false,"strike":false,"code":false,"link":"http://example.com/"},
                {"text":"正文","bold":false,"italic":false,"strike":false,"code":false,"link":null}]}]},
            {"kind":"image","text":null,"missing":null},
            {"kind":"text","text":"后续文字","missing":null}
        ])
    );
    assert!(v1_article.get("relative").is_none());
    assert_business_error(
        call(
            "get_article_version",
            json!({"id": "999", "versionId": v1_id}),
        )
        .unwrap_err(),
        "找不到对应的文章版本",
    );

    for (cmd, args, expected) in [
        (
            "get_version_cover",
            json!({"id": "7", "versionId": v1_id}),
            jpg.as_slice(),
        ),
        (
            "get_version_media",
            json!({"id": "7", "versionId": v1_id, "position": 1}),
            jpg.as_slice(),
        ),
        (
            "get_version_cover",
            json!({"id": "7", "versionId": v2_id}),
            gif.as_slice(),
        ),
        (
            "get_version_media",
            json!({"id": "7", "versionId": v2_id, "position": 1}),
            gif.as_slice(),
        ),
    ] {
        assert!(
            matches!(invoke(&view, cmd, args), Ok(InvokeResponseBody::Raw(bytes)) if bytes == expected),
            "{cmd}"
        );
    }
    assert!(invoke(
        &view,
        "get_version_cover",
        json!({"id": "999", "versionId": v1_id})
    )
    .is_err());
    assert!(invoke(
        &view,
        "get_version_media",
        json!({"id": "7", "versionId": v1_id, "position": 0})
    )
    .is_err());
}
