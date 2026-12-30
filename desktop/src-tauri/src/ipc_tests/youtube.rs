use super::{
    assert_business_error, invoke, invoke_json, json, test, DataRoot, InvokeResponseBody,
    WebviewWindowBuilder,
};
use crate::models::youtube::{
    MetricSnapshot, Metrics, Transcript, TranscriptSegment, TranscriptWordOffset, Video,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use social_dao::repositories::youtube::Youtube;

const ID: &str = "Example_V01";
const CHANNEL_ID: &str = "UC0000000000000000000000";
const TEXT: &str = "用于匹配的唯一词\n逐字稿结尾。";

fn archive_fixture(data: &std::path::Path) -> Vec<u8> {
    let repo = Youtube::open(data).unwrap();
    let png = STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a+XcAAAAASUVORK5CYII=").unwrap();
    let video = Video {
        id: ID.into(),
        channel_id: CHANNEL_ID.into(),
        channel_handle_key: Some("example".into()),
        channel_name: "示例频道".into(),
        title: "视频标题".into(),
        url: format!("https://www.youtube.com/watch?v={ID}"),
        published_date: "2026-05-02".into(),
        duration_ms: None,
    };
    let transcript = Transcript {
        text: TEXT.into(),
        language: None,
        segments: vec![
            TranscriptSegment {
                start_ms: Some(0),
                end_ms: None,
                text: "用于匹配的唯一".into(),
                append: false,
                offsets: vec![TranscriptWordOffset {
                    offset_ms: 0,
                    text: "用于".into(),
                }],
            },
            TranscriptSegment {
                start_ms: Some(452),
                end_ms: Some(700),
                text: "词".into(),
                append: true,
                offsets: vec![TranscriptWordOffset {
                    offset_ms: 12,
                    text: "词".into(),
                }],
            },
            TranscriptSegment {
                start_ms: None,
                end_ms: None,
                text: "逐字稿结尾。".into(),
                append: false,
                offsets: vec![],
            },
        ],
    };
    repo.archive(
        &video,
        &transcript,
        Some(&png),
        &[MetricSnapshot {
            observed_ms: 3_000,
            planned_ms: Some(2_900),
            observed_date: Some("2026-05-03".parse().unwrap()),
            values: Metrics {
                views: Some(i64::MAX),
                likes: Some(0),
                comments: None,
            },
        }],
    )
    .unwrap();
    repo.archive(
        &Video {
            id: "NoCover_001".into(),
            url: "https://www.youtube.com/watch?v=NoCover_001".into(),
            published_date: "2026-05-01".into(),
            ..video
        },
        &Transcript {
            text: "另一篇逐字稿".into(),
            ..transcript
        },
        None,
        &[],
    )
    .unwrap();
    png
}

#[test]
fn ipc_youtube_library_keeps_search_metadata_detail_and_cover_distinct() {
    let dir = tempfile::tempdir().unwrap();
    let png = archive_fixture(dir.path());
    let app = crate::mock_ipc()
        .manage(DataRoot(dir.path().to_owned()))
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |command, args| invoke_json(&view, command, args);
    let found = call(
        "list_youtube_videos",
        json!({"query":{"channelId":CHANNEL_ID,"fromDate":"2026-05-02","toDate":"2026-05-02"}}),
    )
    .unwrap();
    let metrics = json!({
        "views":{"count":"9223372036854775807","observedMs":3000},
        "likes":{"count":"0","observedMs":3000},"comments":null
    });
    assert_eq!(
        found,
        json!([{
            "id":ID,"channelId":CHANNEL_ID,"channelName":"示例频道","channelSpans":[],"titleSpans":[],"title":"视频标题",
            "url":format!("https://www.youtube.com/watch?v={ID}"),"publishedDate":"2026-05-02","durationMs":null,
            "favorite":false,"hasCover":true,"metrics":metrics
        }])
    );
    let pinyin = call(
        "list_youtube_videos",
        json!({"query":{"keyword":"shil shipin 标题","fromDate":"2026-05-02"}}),
    )
    .unwrap();
    assert_eq!(pinyin.as_array().unwrap().len(), 1);
    assert_eq!(pinyin[0]["channelSpans"], json!([[0, 2]]));
    assert_eq!(pinyin[0]["titleSpans"], json!([[0, 4]]));
    assert_eq!(
        call("list_youtube_videos", json!({"query":{"keyword":"唯一词"}})).unwrap(),
        json!([])
    );
    assert_eq!(
        call(
            "list_youtube_videos",
            json!({"query":{"fromDate":"2026-05-03"}})
        )
        .unwrap(),
        json!([])
    );
    for invalid in [
        json!({"keyword":"唯一词"}),
        json!({"query":{"fromMs":2000}}),
        json!({"query":{"fromDate":"2026-05-02T00:00:00Z"}}),
        json!({"query":{"fromDate":"2026-02-29"}}),
        json!({"query":{"fromDate":"2026-05-03","toDate":"2026-05-02"}}),
    ] {
        assert!(call("list_youtube_videos", invalid).is_err());
    }
    assert_eq!(
        call("list_youtube_videos", json!({"query":{"limit":101}}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        call("get_youtube_video", json!({"id":ID})).unwrap(),
        json!({"summary":found[0],"transcript":{"text":TEXT,"language":null,
            "segments":[{"startMs":0,"endMs":null,"text":"用于匹配的唯一","append":false,"offsets":[{"offsetMs":0,"text":"用于"}]},
                        {"startMs":452,"endMs":700,"text":"词","append":true,"offsets":[{"offsetMs":12,"text":"词"}]},
                        {"startMs":null,"endMs":null,"text":"逐字稿结尾。","append":false,"offsets":[]}]}})
    );
    assert_eq!(
        call("youtube_metric_history", json!({"id":ID})).unwrap(),
        json!({"latest":metrics,"snapshots":[{"observedMs":3000,"values":{
            "views":"9223372036854775807","likes":"0","comments":null}}]})
    );
    assert_business_error(
        call("get_youtube_video", json!({"id":"not-existed"})).unwrap_err(),
        "未找到已归档视频",
    );
    assert!(matches!(
        invoke(&view, "get_youtube_cover", json!({"id":ID})),
        Ok(InvokeResponseBody::Raw(bytes)) if bytes == png
    ));
    assert!(matches!(
        invoke(&view, "get_youtube_cover", json!({"id":"NoCover_001"})),
        Ok(InvokeResponseBody::Raw(bytes)) if bytes.is_empty()
    ));
    assert!(invoke(&view, "get_youtube_cover", json!({"id":"missing"})).is_err());
    assert!(invoke(&view, "get_youtube_cover", json!({"id":10})).is_err());
    crate::db::open(dir.path())
        .unwrap()
        .execute(
            "UPDATE youtube_videos SET cover=x'001122' WHERE video_id=?1",
            [ID],
        )
        .unwrap();
    assert!(invoke(&view, "get_youtube_cover", json!({"id":ID})).is_err());
}

#[test]
fn ipc_youtube_follow_opens_previously_archived_videos_without_binding_channel() {
    let dir = tempfile::tempdir().unwrap();
    archive_fixture(dir.path());
    let app = crate::mock_ipc()
        .manage(DataRoot(dir.path().to_owned()))
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |command, args| invoke_json(&view, command, args).unwrap();
    assert_eq!(call("list_follows", json!({})), json!([]));
    let follow = |handle| {
        call(
            "follow",
            json!({"url":format!("https://www.youtube.com/@{handle}"),"name":"示例频道","notes":""}),
        )
        .as_i64()
        .unwrap()
    };
    let channel_id = |id| call("youtube_channel_id", json!({"accountId":id}));
    let original = follow("ExAmPlE");
    let same_name = follow("SomeoneElse");
    assert!(channel_id(same_name).is_null());
    let known = channel_id(original);
    assert_eq!(known, CHANNEL_ID);
    let found = call("list_youtube_videos", json!({"query":{"channelId": known}}));
    assert_eq!(found.as_array().unwrap().len(), 2);
    assert_eq!(found[0]["id"], ID);
    assert!(found[0].get("channelHandleKey").is_none());

    let accounts = social_dao::repositories::account::Accounts::open(dir.path()).unwrap();
    assert_eq!(accounts.youtube_channel_id(original).unwrap(), None);
    assert_eq!(call("youtube_history", json!({})), json!([]));
    let db = crate::db::open(dir.path()).unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM account_sync", [], |row| row
            .get::<_, u32>(0))
            .unwrap(),
        0
    );

    let other_id = "UC1111111111111111111111";
    let repo = Youtube::open(dir.path()).unwrap();
    let detail = repo.detail(ID).unwrap().unwrap();
    assert!(repo
        .archive(
            &Video {
                id: "OtherVid001".into(),
                channel_id: other_id.into(),
                url: "https://www.youtube.com/watch?v=OtherVid001".into(),
                ..detail.summary.video
            },
            &detail.transcript,
            None,
            &[],
        )
        .unwrap());
    assert!(channel_id(original).is_null());
    accounts.bind_youtube_channel(original, CHANNEL_ID).unwrap();
    assert_eq!(channel_id(original), CHANNEL_ID);

    db.execute(
        "UPDATE youtube_videos SET channel_handle_key='someoneelse' WHERE channel_id=?1",
        [CHANNEL_ID],
    )
    .unwrap();
    assert!(channel_id(same_name).is_null());
    assert_eq!(channel_id(original), CHANNEL_ID);
}

#[test]
fn ipc_youtube_favorite_count_is_independent_of_search_and_pagination() {
    let dir = tempfile::tempdir().unwrap();
    archive_fixture(dir.path());
    let app = crate::mock_ipc()
        .manage(DataRoot(dir.path().to_owned()))
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |command, args| invoke_json(&view, command, args);
    let set = |id, enabled| call("set_youtube_favorite", json!({"id":id,"enabled":enabled}));
    let count = || call("youtube_favorite_count", json!({})).unwrap();
    let list = |query| call("list_youtube_videos", json!({"query":query})).unwrap();
    let detail = || call("get_youtube_video", json!({"id":ID})).unwrap();
    let original = detail();
    assert_eq!(count(), 0);
    assert_eq!(list(json!({"favoritesOnly":true})), json!([]));
    for _ in 0..2 {
        assert!(set(ID, true).unwrap().is_null());
    }
    assert_eq!(count(), 1);
    assert_eq!(detail()["summary"]["favorite"], true);
    let only_saved = list(json!({"favoritesOnly":true}));
    assert_eq!(only_saved, json!([detail()["summary"]]));
    assert_eq!(
        list(json!({"favoritesOnly":false}))
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(set("missing", true).is_err());
    assert_eq!(count(), 1);

    assert!(set("NoCover_001", true).unwrap().is_null());
    assert_eq!(
        list(json!({"favoritesOnly":true,"limit":1}))
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        list(json!({"favoritesOnly":true,"keyword":"未命中"})),
        json!([])
    );
    assert_eq!(count(), 2);
    assert!(set(ID, false).unwrap().is_null());
    assert_eq!(count(), 1);
    assert_eq!(list(json!({"favoritesOnly":true}))[0]["id"], "NoCover_001");
    assert_eq!(detail(), original);
}

#[test]
fn ipc_youtube_collection_request_rejects_invalid_inputs_without_tasks() {
    let dir = tempfile::tempdir().unwrap();
    let app = crate::mock_ipc()
        .manage(DataRoot(dir.path().to_owned()))
        .manage(crate::services::archive::Batch::default())
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |command, args| invoke_json(&view, command, args);
    for request in [
        json!({"mode":"youtubeChannels","accountIds":[],"days":1}),
        json!({"mode":"youtubeChannels","accountIds":null,"days":0}),
        json!({"mode":"youtubeChannels","accountIds":null,"days":-1}),
        json!({"mode":"youtubeChannels","accountIds":null,"days":1.5}),
        json!({"mode":"youtubeChannels","accountIds":null,"days":1,"minutes":60}),
        json!({"mode":"youtubeChannels","accountIds":[9_007_199_254_740_992_i64],"days":1}),
        json!({"mode":"youtubeRetry","taskId":9_007_199_254_740_992_i64}),
        json!({"mode":"authors","platform":"youtube","content":["post"]}),
    ] {
        assert!(
            call(
                "collect_content",
                json!({"request":request,"progress":"__CHANNEL__:42"})
            )
            .is_err(),
            "{request}"
        );
    }
    assert!(call("youtube_details", json!({"id":1})).is_err());
    assert!(call("youtube_details", json!({"taskId":1})).is_err());
    assert_eq!(call("youtube_history", json!({})).unwrap(), json!([]));
}

#[test]
fn ipc_youtube_existing_link_returns_a_task_reference_without_remote_work() {
    let dir = tempfile::tempdir().unwrap();
    archive_fixture(dir.path());
    let app = crate::mock_ipc()
        .manage(DataRoot(dir.path().to_owned()))
        .manage(crate::services::archive::Batch::default())
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |command, args| invoke_json(&view, command, args).unwrap();
    let result = call(
        "collect_content",
        json!({
            "request":{"mode":"link","url":format!("https://youtu.be/{ID}")},
            "progress":"__CHANNEL__:42"
        }),
    );
    let task_id = result["taskId"].as_i64().unwrap();
    assert_eq!(
        result,
        json!({"mode":"youtube","taskId":task_id,"status":"success",
        "videoId":ID,"existing":true})
    );
    let history = call("youtube_history", json!({}));
    assert_eq!(history.as_array().unwrap().len(), 1);
    assert_eq!(history[0]["kind"], "link");
    assert_eq!(history[0]["trigger"], "manual");
    let details = call("youtube_details", json!({"taskId":task_id}));
    assert_eq!(details["task"], history[0]);
    assert_eq!(details["attempts"][0]["target"]["videoId"], ID);
    assert_eq!(details["attempts"][0]["result"]["status"], "success");
    assert_eq!(call("list_follows", json!({})), json!([]));
}

/// A control targets the active channel run by safe integer taskId and accepts
/// only pause/continue/stop. Rejection has no effect on persisted tasks.
#[test]
fn ipc_youtube_control_binds_task_id_and_rejects_non_channel_or_inactive_runs() {
    let dir = tempfile::tempdir().unwrap();
    archive_fixture(dir.path());
    let app = crate::mock_ipc()
        .manage(DataRoot(dir.path().to_owned()))
        .manage(crate::services::archive::Batch::default())
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |command, args| invoke_json(&view, command, args);
    let result = call(
        "collect_content",
        json!({
            "request": {"mode":"link","url":format!("https://youtu.be/{ID}")},
            "progress":"__CHANNEL__:42"
        }),
    )
    .unwrap();
    let task_id = result["taskId"].as_i64().unwrap();
    let history = call("youtube_history", json!({})).unwrap();
    assert_eq!(history[0]["stopped"], false);
    let details = call("youtube_details", json!({"taskId":task_id})).unwrap();
    assert!(details["run"].is_null());
    for action in ["pause", "continue", "stop"] {
        assert_business_error(
            call("control_youtube", json!({"taskId":task_id,"action":action})).unwrap_err(),
            "该 YouTube 频道采集任务未在运行",
        );
    }
    for invalid in [
        json!({"id":task_id,"action":"pause"}),
        json!({"taskId":9_007_199_254_740_992_i64,"action":"pause"}),
        json!({"taskId":task_id,"action":"resume"}),
    ] {
        assert!(call("control_youtube", invalid).is_err());
    }
    assert_eq!(call("youtube_history", json!({})).unwrap(), history);
    let interrupted = |error| {
        let store = Youtube::open(dir.path()).unwrap();
        let task = crate::models::youtube::NewTask {
            kind: crate::models::youtube::TaskKind::Link,
            trigger: crate::models::youtube::TaskTrigger::Manual,
            source_task_id: None,
            planned_ms: None,
            started_ms: 3_000,
        };
        let (id, _) = store.start_task(&task, &[]).unwrap();
        store
            .finish_task(
                id,
                crate::models::youtube::TaskStatus::Interrupted,
                3_100,
                Some(error),
            )
            .unwrap();
        call("youtube_details", json!({"taskId":id})).unwrap()["task"].clone()
    };
    assert_eq!(
        interrupted(crate::models::youtube::USER_STOP_REASON)["stopped"],
        true
    );
    let recovered = interrupted("上次退出时 YouTube 任务未完成");
    assert_eq!(recovered["status"], "interrupted");
    assert_eq!(recovered["stopped"], false);
}
