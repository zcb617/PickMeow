use super::*;
use crate::commands::contracts::BatchEvent;
use crate::models::{
    archive::AuthorProgress,
    batch::{Event, Outcome, Summary, Trigger},
    browser::Browser,
    metrics::Review,
};
use social_service::services::short_post::{short_post_service, ShortPostService};
use tauri::Manager;

#[test]
fn ipc_task_history_details_and_screenshots() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let db = db::open(data).unwrap();
    let app = crate::mock_ipc()
        .manage(DataRoot(data.to_owned()))
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let read = |name, args| invoke_json(&view, name, args).unwrap();
    assert_eq!(
        read("batch_history", json!({})),
        json!({"operations":[],"records":[],"prior":[],"pending":[]})
    );
    assert!(invoke(&view, "short_post_history", json!({})).is_err());
    assert_eq!(
        read("short_post_history", json!({"latestOnly":false})),
        json!([])
    );
    crate::services::account::follow(data, "https://x.com/one", "", "").unwrap();
    crate::services::short_post::prepare(data, 100, 777)
        .unwrap()
        .unwrap();
    let tasks = read("short_post_history", json!({"latestOnly":true}));
    let task = &tasks[0];
    assert_eq!(task["status"], "running");
    assert_eq!(task["from"], 100);
    assert_eq!(task["to"], 777);
    assert_eq!(task["total"], 1);
    assert_eq!(task["completed"], 0);
    assert_eq!(task["added"], 0);
    assert!(task["ended"].is_null());
    assert_eq!(
        read("short_post_details", json!({"id": task["id"]})),
        json!([{
            "handle":"one", "hasScreenshot":false, "from":100,"to":777,"coveredThrough":null,"status":null,"added":0,"error":null
        }])
    );
    assert!(invoke(&view, "short_post_details", json!({})).is_err());
    assert!(invoke(&view, "short_post_details", json!({"id": i64::MAX})).is_err());
    short_post_service().recover(data).unwrap();
    assert_eq!(
        read("short_post_history", json!({"latestOnly":false}))[0]["status"],
        "interrupted"
    );
    let snapshot = json!({"trigger":"scheduled", "browser":"docker", "started":10,"handles":["alice"],"source":null,"added":1,"outcomes":{"alice":"complete"}});
    let detail = json!({"sequence":1,"at":20,"handle":"alice","retry":false,"outcome":"complete","images":1,
        "report":{"from":5,"to":10,"found":1,"added":1,"existing":0,"partial":1,"first":"23"}});
    db.execute("INSERT INTO batch_runs(id,snapshot,state,ended_ms,review_plan) VALUES(7,?1,'finished',30,1)",[snapshot.to_string()]).unwrap();
    db.execute("INSERT INTO batch_attempts(run_id,sequence,detail,screenshots,media_indexed) VALUES(7,1,?1,?2,0)",
        [detail.to_string(),json!(["X-test.jpg"]).to_string()]).unwrap();
    db.execute_batch("INSERT INTO articles(article_id,source_url,author_handle,author_name,title,body,content_state,archive_root,relative_dir)
        VALUES('23','https://x.com/alice/status/23','@alice','Alice','文章','正文','full','根目录','23');
        INSERT INTO metric_reviews VALUES(7,'23',25,'failed','未取得数据');
        INSERT INTO metric_reviews VALUES(NULL,'23',35,'skipped',NULL);").unwrap();
    let args = json!({"id":7});
    let old = read("batch_details", args.clone());
    assert_eq!(old[0]["report"].get("missing_items"), Some(&Value::Null));
    assert!(old[0]["report"].get("missing_media").is_none());
    assert!(old[0].get("screenshots").is_none());
    assert_eq!(old[0]["image_labels"], json!([]));
    assert_eq!(old[0]["report"]["skipped"], 0);
    assert_eq!(old[0]["report"]["failed"], 0);
    assert_eq!(old[0]["report"]["items"], json!([]));
    let mut updated = detail.clone();
    updated["image_labels"] = json!(["帖子 23 采集失败现场"]);
    updated["report"]["found"] = json!(2);
    updated["report"]["skipped"] = json!(1);
    updated["report"]["items"] = json!([{"id":"24","url":"https://x.com/alice/status/24","title":null,"kind":"paywall","reason":"付费订阅专属"}]);
    db.execute(
        "UPDATE batch_attempts SET detail=?1 WHERE run_id=7",
        [updated.to_string()],
    )
    .unwrap();
    db.execute_batch(
        "UPDATE batch_attempts SET media_indexed=1 WHERE run_id=7;
        INSERT INTO batch_media(run_id,sequence,article_id,remaining) VALUES (7,1,'23',4);",
    )
    .unwrap();
    let history = read("batch_history", json!({}));
    let record = &history["records"][0];
    assert_eq!(
        record["authorCounts"],
        json!({"success":1,"failed":0,"skipped":0})
    );
    assert_eq!(record["discoveryStatus"], "success");
    assert_eq!(record["overallStatus"], "partial");
    assert_eq!(record["trigger"], "scheduled");
    assert_eq!(record["specified"], false);
    assert_eq!(
        record["media"],
        json!({"articles":1,"remaining":4,"saved":0,"planned":null,"unverified":false})
    );
    assert_eq!(history["operations"][0]["kind"], "metrics");
    assert_eq!(history["operations"][0]["outcome"], "skipped");
    let details = read("batch_details", args);
    assert_eq!(details[0]["image_labels"], updated["image_labels"]);
    assert_eq!(details[0]["report"]["items"], updated["report"]["items"]);
    assert_eq!(details[0]["report"]["skipped"], 1);
    assert_eq!(details[0]["report"]["partial"], 1);
    assert_eq!(details[0]["report"]["missing_items"], 4);
    let path = data.join("采集失败截图");
    std::fs::create_dir_all(&path).unwrap();
    // 任务详情只公开 hasScreenshot；按任务编号和作者只读原始 JPEG，无事件、不接受路径。
    let post_image = |handle: &str| {
        invoke(
            &view,
            "short_post_screenshot",
            json!({"id":task["id"],"handle":handle}),
        )
    };
    assert!(post_image("one").is_err());
    let name = format!("X-20261230T000000.000Z-one-短文-{}-.tmp.jpg", task["id"]);
    std::fs::write(path.join(name), b"\xff\xd8\xff").unwrap();
    assert_eq!(
        read("short_post_details", json!({"id":task["id"]}))[0]["hasScreenshot"],
        true
    );
    assert!(matches!(post_image("one"),Ok(InvokeResponseBody::Raw(raw)) if raw==b"\xff\xd8\xff"));
    assert!(post_image("../one").is_err());
    let capture = |index| {
        invoke(
            &view,
            "batch_screenshot",
            json!({"id":7,"sequence":1,"index":index}),
        )
    };
    for bytes in [b"\xff\xd8\xff".as_slice(), &[]] {
        std::fs::write(path.join("X-test.jpg"), bytes).unwrap();
        assert!(matches!(capture(0),Ok(InvokeResponseBody::Raw(raw)) if raw==bytes));
    }
    assert!(capture(-1).is_err());
    assert!(capture(1).is_err());
    for id in [json!(1.5), json!("7"), json!(9_007_199_254_740_992_i64)] {
        assert!(invoke(&view, "batch_details", json!({"id":id})).is_err());
    }
    db.execute("UPDATE batch_runs SET ended_ms=?1 WHERE id=7", [i64::MAX])
        .unwrap();
    assert!(invoke(&view, "batch_history", json!({})).is_err());
}

#[test]
fn ipc_watch_batch_replays_then_delivers_live_messages() {
    let (tx, rx) = std::sync::mpsc::channel();
    let app = crate::mock_ipc()
        .manage(archive::Batch::default())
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
    let batch = app.state::<archive::Batch>();
    batch.schedule_error("prior".into());
    assert!(invoke(&view, "watch_batch", json!({})).is_err());
    assert!(
        invoke_json(&view, "watch_batch", json!({"progress":"__CHANNEL__:42"}))
            .unwrap()
            .is_null()
    );
    batch.schedule_error("live".into());
    for (index, message) in ["prior", "live"].into_iter().enumerate() {
        assert_eq!(
            rx.try_recv().unwrap(),
            (42, index, json!({"type":"scheduleerror","message":message}))
        );
    }
    batch.posts_changed(Some("短文异常".into()));
    batch.posts_changed(None);
    for error in [Some("短文异常"), None] {
        assert_eq!(
            rx.try_recv().unwrap().2,
            json!({"type":"postschanged","error":error})
        );
    }
    batch.youtube_changed(Some("视频异常".into()));
    assert_eq!(
        rx.try_recv().unwrap().2,
        json!({"type":"youtubechanged","error":"视频异常"})
    );
    assert!(
        invoke_json(&view, "watch_batch", json!({"progress":"__CHANNEL__:43"}))
            .unwrap()
            .is_null()
    );
    assert_eq!(
        rx.try_recv().unwrap(),
        (43, 0, json!({"type":"youtubechanged","error":"视频异常"}))
    );
    assert_eq!(
        rx.try_recv().unwrap(),
        (43, 1, json!({"type":"scheduleerror","message":"live"}))
    );
    batch.youtube_changed(None);
    assert_eq!(
        rx.try_recv().unwrap(),
        (43, 2, json!({"type":"youtubechanged","error":null}))
    );
    assert!(rx.try_recv().is_err());
}

#[test]
fn ipc_batch_events_retain_wire_shape_and_reject_invalid_progress() {
    let events = [
        Event::Start {
            trigger: Trigger::Scheduled,
            specified: false,
            handles: vec!["alice".into()],
            to: 42,
            browser: Browser::Docker,
        },
        Event::Working {
            handle: "alice".into(),
            retry: false,
            progress: Some(AuthorProgress {
                phase: "scan",
                found: 1,
                done: 0,
            }),
        },
        Event::Attempt {
            handle: "alice".into(),
            retry: false,
            outcome: Outcome::Complete,
            message: None,
            report: None,
        },
        Event::Review {
            progress: Review::default(),
        },
        Event::Paused {
            reason: "pause".into(),
        },
        Event::BrowserWaiting { waiting: true },
        Event::BrowserWaiting { waiting: false },
        Event::PostsBrowserWaiting { waiting: true },
        Event::PostsBrowserWaiting { waiting: false },
        Event::Finished {
            summary: Summary {
                stopped: false,
                failed: 0,
            },
        },
        Event::Aborted {
            message: "stop".into(),
        },
        Event::ScheduleError {
            message: "error".into(),
        },
    ];
    for event in events {
        let expected = serde_json::to_value(&event).unwrap();
        assert_eq!(
            serde_json::to_value(BatchEvent::try_from(event).unwrap()).unwrap(),
            expected
        );
    }
    assert!(BatchEvent::try_from(Event::Working {
        handle: "alice".into(),
        retry: false,
        progress: Some(AuthorProgress {
            phase: "unexpected",
            found: 1,
            done: 0
        })
    })
    .is_err());
    assert!(BatchEvent::try_from(Event::Start {
        trigger: Trigger::Retry,
        specified: false,
        handles: vec![],
        to: i64::MAX,
        browser: Browser::Docker
    })
    .is_err());
}
