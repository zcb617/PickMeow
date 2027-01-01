//! B 站 command contracts (Vue → src/api → Command → Service; no direct storage calls).
//!
//! | Command / flat request | Service / response and effects |
//! | --- | --- |
//! | preview_bilibili_profile {url} | account preview; {channelId,name,url}, no follow/avatar writes |
//! | refresh_bilibili_profile {id} | account refresh; null, preserves custom name/notes/enabled |
//! | bilibili_avatars {} | account avatars; UID → local data URL map, read-only |
//! | bilibili_history {} / bilibili_details {taskId} | history/details, newest tasks / ordered attempts; includes placeholdersAdded, failures, Cookies hints and nullable live run |
//! | bilibili_run_state {taskId?} | current_run_state; omitted/null means current, stale/inactive means null |
//! | control_bilibili_run {taskId,action} | control; pause/continue/stop, null success, notifies BilibiliChanged |
//! | list_bilibili_videos {query} | list_cards; BV cards including placeholders; keyword/title/UP/pinyin, dates, favorites, sort, limit/offset |
//! | bilibili_channels {} / bilibili_channel_id {accountId} | archived/placeholder UP list / followed UP UID; read-only |
//! | get_bilibili_video {bvid} | video_detail; {summary,parts}, complete part directory ascending, uncollected transcript/language/collectedMs null and segments [] |
//! | get_bilibili_cover {bvid} | cover; raw ArrayBuffer, no cover = empty, missing/invalid = string rejection |
//! | set_bilibili_favorite {bvid,enabled} / bilibili_favorite_count {} | BV-level local favorite only / total, no transcript changes |
//! | open_bilibili_source {bvid,part?} / open_bilibili_channel {channelId} | validated local BV/part or UID, system browser only, no playback timestamp |
//! | bilibili_metric_history {bvid} / sync_bilibili_metrics {bvid} | local history / explicit online observation, three independent latest values; no transcript refetch |
//!
//! JSON success/rejection uses the four-key ApiResponse envelope; no data = null, no
//! content = [], unknown metrics = null, known zero = decimal "0". Task/account IDs
//! and Unix milliseconds must be safe integers; BV/UID are strings. Publication
//! dates are inclusive local YYYY-MM-DD; transcript times remain relative milliseconds.
//! Only collection/control/metric notifications use the existing BilibiliChanged side
//! channel; reads have no events. No automatic request retry or fallback to YouTube.
//! Business validation and external URL building stay in Service/platform adapters.
use super::{
    assert_business_error, invoke, invoke_json, json, test, DataRoot, InvokeResponseBody,
    WebviewWindowBuilder,
};
use crate::models::bilibili::*;
use social_dao::repositories::bilibili::{Archive, Bilibili};

#[cfg(unix)]
#[test]
fn ipc_bilibili_preview_refresh_and_metric_sync_use_real_command_bindings() {
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};
    if std::env::var_os("SOCIAL_BILIBILI_IPC_FIXTURE").is_none() {
        let bin = tempfile::tempdir().unwrap();
        fs::write(bin.path().join("ytd"), r#"#!/usr/bin/python3
import json, pathlib, sys
root=pathlib.Path(__file__).parent
a=sys.argv[1:]; action,url=a[:2]
with (root/'calls').open('a') as out: out.write(action+'\n')
if action=='channel':
 data={'channelId':'123','channelName':(root/'name').read_text(),'avatarUrl':None}
elif action=='info':
 bv=url.split('/video/')[1].split('?')[0]
 data={'id':bv,'uploader_id':'123','uploader':'张三','title':'编程教程','webpage_url':'https://www.bilibili.com/video/'+bv,'upload_date':'20260502','duration':1,'view_count':21,'like_count':0,'comment_count':None,'part_count':1,'parts':[{'part':1,'title':'第1集','duration':1,'url':'https://www.bilibili.com/video/'+bv+'?p=1'}]}
else: raise AssertionError(action)
print(json.dumps({'ok':True,'data':data}))
"#).unwrap();
        fs::set_permissions(bin.path().join("ytd"), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(bin.path().join("name"), "真实昵称").unwrap();
        let result = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "ipc_tests::bilibili::ipc_bilibili_preview_refresh_and_metric_sync_use_real_command_bindings", "--nocapture"])
            .env("PATH", bin.path()).env("SOCIAL_BILIBILI_IPC_FIXTURE", bin.path()).output().unwrap();
        assert!(
            result.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
        assert_eq!(
            fs::read_to_string(bin.path().join("calls")).unwrap(),
            "channel\nchannel\nchannel\ninfo\n"
        );
        return;
    }
    let (dir, _app, view) = fixture();
    let call = |cmd, args| invoke_json(&view, cmd, args);
    let url = "https://space.bilibili.com/123/video?from=test";
    assert_eq!(
        call("preview_bilibili_profile", json!({"url":url})).unwrap(),
        json!({"channelId":"123","name":"真实昵称","url":"https://space.bilibili.com/123"})
    );
    assert_eq!(call("list_follows", json!({})).unwrap(), json!([]));
    assert_eq!(call("bilibili_avatars", json!({})).unwrap(), json!({}));
    let id = call(
        "follow",
        json!({"url":url,"name":"自定义","notes":"保留备注","bilibiliEnabled":false}),
    )
    .unwrap();
    fs::write(
        std::path::PathBuf::from(std::env::var_os("SOCIAL_BILIBILI_IPC_FIXTURE").unwrap())
            .join("name"),
        "刷新昵称",
    )
    .unwrap();
    assert!(call("refresh_bilibili_profile", json!({"id":id}))
        .unwrap()
        .is_null());
    let followed = call("list_follows", json!({})).unwrap();
    assert_eq!(followed[0]["name"], "自定义");
    assert_eq!(followed[0]["notes"], "保留备注");
    assert_eq!(followed[0]["enabled"], false);
    let history = call("sync_bilibili_metrics", json!({"bvid":SINGLE})).unwrap();
    assert_eq!(history["latest"]["views"]["count"], "21");
    assert_eq!(history["latest"]["likes"]["count"], "0");
    assert_eq!(history["latest"]["comments"]["count"], "7");
    assert!(history["snapshots"][0]["values"]["comments"].is_null());
    assert_eq!(
        call("bilibili_metric_history", json!({"bvid":SINGLE})).unwrap(),
        history
    );
    assert_eq!(
        call("get_bilibili_video", json!({"bvid":SINGLE})).unwrap()["parts"][0]["transcript"],
        TEXT
    );
    let db = crate::db::open(dir.path()).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM bilibili_tasks WHERE kind='metrics' AND status='success'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM youtube_tasks", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

const SINGLE: &str = "BV0000000001";
const MULTI: &str = "BV0000000002";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfixture";
const TEXT: &str = "[00:01] 原始逐字稿\n保留换行 ÄÖ！";

fn fixture() -> (
    tempfile::TempDir,
    tauri::App<test::MockRuntime>,
    tauri::WebviewWindow<test::MockRuntime>,
) {
    let dir = tempfile::tempdir().unwrap();
    let repo = Bilibili::open(dir.path()).unwrap();
    for (bvid, count) in [(SINGLE, 1), (MULTI, 3)] {
        let video = Video {
            bvid: bvid.into(),
            channel_id: "123".into(),
            channel_name: "张三".into(),
            title: "编程教程".into(),
            url: format!("https://www.bilibili.com/video/{bvid}"),
            published_date: "2026-05-02".into(),
            duration_ms: Some(1000),
            part_count: count,
        };
        let parts: Vec<_> = (1..=count)
            .map(|part| Part {
                part,
                title: format!("第{part}集"),
                url: format!("{}?p={part}", video.url),
                duration_ms: Some(i64::from(part) * 1000),
            })
            .collect();
        if count > 1 {
            repo.save_placeholder(&video, &parts, None, &[]).unwrap();
        }
        if count == 1 {
            repo.archive(&Archive {
                video: &video,
                part: &parts[0],
                collected_ms: 3000,
                cover: Some(PNG),
                transcript: &Transcript {
                    text: TEXT.into(),
                    language: Some("zh".into()),
                    segments: vec![TranscriptSegment {
                        start_ms: Some(1000),
                        end_ms: None,
                        text: "原始逐字稿".into(),
                        append: true,
                        offsets: vec![TranscriptWordOffset {
                            offset_ms: 12,
                            text: "原始".into(),
                        }],
                    }],
                },
                snapshots: &[MetricSnapshot {
                    observed_ms: 4000,
                    planned_ms: None,
                    observed_date: None,
                    values: Metrics {
                        views: Some(i64::MAX),
                        likes: Some(0),
                        comments: Some(7),
                    },
                }],
            })
            .unwrap();
        }
    }
    let app = crate::mock_ipc()
        .manage(DataRoot(dir.path().to_owned()))
        .manage(crate::services::archive::Batch::default())
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    (dir, app, view)
}

// Desktop list is card-level (includes placeholders); detail always returns the full directory.
// Only favorite writes occur here. No events or online collection are triggered by reads.
#[test]
fn ipc_bilibili_cards_directory_and_transcript_preserve_distinct_granularity() {
    let (_dir, _app, view) = fixture();
    let call = |cmd, args| invoke_json(&view, cmd, args);
    let cards = call("list_bilibili_videos", json!({"query":{}})).unwrap();
    assert_eq!(cards.as_array().unwrap().len(), 2);
    let single = cards
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["bvid"] == SINGLE)
        .unwrap();
    assert_eq!(single["partCount"], 1);
    assert_eq!(single["collectedParts"], 1);
    assert_eq!(
        single["metrics"],
        json!({"views":{"count":i64::MAX.to_string(),"observedMs":4000},"likes":{"count":"0","observedMs":4000},"comments":{"count":"7","observedMs":4000}})
    );
    assert_eq!(single["durationMs"], 1000);
    let detail = call("get_bilibili_video", json!({"bvid":SINGLE})).unwrap();
    assert_eq!(&detail["summary"], single);
    assert_eq!(
        detail["parts"],
        json!([{"part":1,"videoId":SINGLE,"partTitle":"第1集","sourceUrl":format!("https://www.bilibili.com/video/{SINGLE}?p=1"),"durationMs":1000,"collectedMs":3000,"collected":true,"transcript":TEXT,"language":"zh","segments":[{"startMs":1000,"endMs":null,"text":"原始逐字稿","append":true,"offsets":[{"offsetMs":12,"text":"原始"}]}]}])
    );
    let detail = call("get_bilibili_video", json!({"bvid":MULTI})).unwrap();
    assert_eq!(detail["summary"]["collectedParts"], 0);
    for (n, part) in detail["parts"].as_array().unwrap().iter().enumerate() {
        assert_eq!(part["part"], n + 1);
        assert_eq!(part["collected"], false);
        for key in ["collectedMs", "transcript", "language"] {
            assert!(part[key].is_null());
        }
        assert_eq!(part["segments"], json!([]));
    }
    let pinyin = call("list_bilibili_videos", json!({"query":{"keyword":"zhangsan biancheng","channelId":"123","fromDate":"2026-05-02","toDate":"2026-05-02"}})).unwrap();
    assert_eq!(pinyin.as_array().unwrap().len(), 2);
    assert_eq!(pinyin[0]["channelSpans"], json!([[0, 2]]));
    assert_eq!(pinyin[0]["titleSpans"], json!([[0, 2]]));
    assert_eq!(
        call("bilibili_channels", json!({})).unwrap(),
        json!([{"id":"123","name":"张三"}])
    );
    assert_eq!(
        call(
            "list_bilibili_videos",
            json!({"query":{"keyword":"原始逐字稿"}})
        )
        .unwrap(),
        json!([])
    );
    for args in [
        json!({"keyword":"编程"}),
        json!({"query":{"limit":0}}),
        json!({"query":{"fromMs":0}}),
        json!({"query":{"fromDate":"2026-02-29"}}),
        json!({"query":{"fromDate":"2026-05-03","toDate":"2026-05-02"}}),
    ] {
        assert!(call("list_bilibili_videos", args).is_err());
    }
    assert!(call("get_bilibili_video", json!({"id":SINGLE})).is_err());
    assert_business_error(
        call("get_bilibili_video", json!({"bvid":"missing"})).unwrap_err(),
        "未找到 B 站稿件",
    );
}

#[test]
fn ipc_bilibili_cover_is_raw_and_favorites_metrics_are_bv_scoped() {
    let (dir, _app, view) = fixture();
    let call = |cmd, args| invoke_json(&view, cmd, args);
    for (bvid, expected) in [(SINGLE, PNG), (MULTI, &[][..])] {
        assert!(
            matches!(invoke(&view, "get_bilibili_cover", json!({"bvid":bvid})), Ok(InvokeResponseBody::Raw(bytes)) if bytes == expected)
        );
    }
    for args in [
        json!({"bvid":"missing"}),
        json!({"bvid":7}),
        json!({"id":SINGLE}),
    ] {
        assert!(invoke(&view, "get_bilibili_cover", args).is_err());
    }
    assert_eq!(call("bilibili_favorite_count", json!({})).unwrap(), 0);
    for _ in 0..2 {
        assert!(call(
            "set_bilibili_favorite",
            json!({"bvid":MULTI,"enabled":true})
        )
        .unwrap()
        .is_null());
    }
    assert_eq!(call("bilibili_favorite_count", json!({})).unwrap(), 1);
    let saved = call(
        "list_bilibili_videos",
        json!({"query":{"favoritesOnly":true}}),
    )
    .unwrap();
    assert_eq!(saved.as_array().unwrap().len(), 1);
    assert_eq!(saved[0]["bvid"], MULTI);
    assert!(call(
        "set_bilibili_favorite",
        json!({"bvid":"missing","enabled":true})
    )
    .is_err());
    assert!(call(
        "set_bilibili_favorite",
        json!({"bvid":MULTI,"enabled":false})
    )
    .unwrap()
    .is_null());
    assert_eq!(call("bilibili_favorite_count", json!({})).unwrap(), 0);
    let history = call("bilibili_metric_history", json!({"bvid":SINGLE})).unwrap();
    assert_eq!(
        history["snapshots"],
        json!([{"observedMs":4000,"values":{"views":i64::MAX.to_string(),"likes":"0","comments":"7"}}])
    );
    assert_eq!(
        call("bilibili_metric_history", json!({"bvid":MULTI})).unwrap(),
        json!({"latest":{"views":null,"likes":null,"comments":null},"snapshots":[]})
    );
    assert!(call("sync_bilibili_metrics", json!({"bvid":"missing"})).is_err());
    assert_eq!(
        call("bilibili_metric_history", json!({"bvid":SINGLE})).unwrap(),
        history
    );
    let db = crate::db::open(dir.path()).unwrap();
    db.execute(
        "UPDATE bilibili_videos SET cover=x'001122' WHERE bvid=?1",
        [SINGLE],
    )
    .unwrap();
    assert!(invoke(&view, "get_bilibili_cover", json!({"bvid":SINGLE})).is_err());
}

// taskId is a safe JSON integer; inactive/old IDs never control a later run.
#[test]
fn ipc_bilibili_history_details_run_state_and_controls_keep_task_identity() {
    let (dir, _app, view) = fixture();
    let call = |cmd, args| invoke_json(&view, cmd, args);
    assert_eq!(call("bilibili_history", json!({})).unwrap(), json!([]));
    for args in [json!({}), json!({"taskId":null}), json!({"taskId":1})] {
        assert!(call("bilibili_run_state", args).unwrap().is_null());
    }
    let repo = Bilibili::open(dir.path()).unwrap();
    let (id, _) = repo
        .start_task(
            &NewTask {
                kind: TaskKind::Link,
                trigger: TaskTrigger::Manual,
                source_task_id: None,
                planned_ms: None,
                started_ms: 100,
            },
            &[AttemptTarget {
                stage: AttemptStage::Transcript,
                account_id: None,
                channel_id: Some("123".into()),
                video_id: Some(MULTI.into()),
                name: "合成选集".into(),
                window: None,
                automatic_retry: false,
            }],
        )
        .unwrap();
    repo.begin_attempt(id, 1).unwrap();
    repo.record_restriction(
        id,
        &RestrictionEvent {
            at_ms: 200,
            reason: Restriction::Http412,
            paused: true,
        },
    )
    .unwrap();
    let reason = "HTTP 412，请检查或配置 B 站 Cookies 文件";
    repo.finish_attempt(
        id,
        1,
        None,
        &AttemptResult {
            status: AttemptStatus::Failed,
            added: 0,
            placeholders_added: 0,
            complete_scan: false,
            failures: vec![VideoFailure {
                video_id: MULTI.into(),
                reason: reason.into(),
            }],
            reason: Some(reason.into()),
        },
    )
    .unwrap();
    repo.finish_task(id, TaskStatus::Failed, 300, Some(reason))
        .unwrap();
    let task = call("bilibili_history", json!({})).unwrap()[0].clone();
    assert_eq!(task["id"], id);
    assert_eq!(task["placeholdersAdded"], 0);
    assert_eq!(task["status"], "failed");
    let details = call("bilibili_details", json!({"taskId":id})).unwrap();
    assert_eq!(details["task"], task);
    assert!(details["run"].is_null());
    assert_eq!(
        details["attempts"][0]["restrictions"],
        json!([{"atMs":200,"reason":"http412","paused":true}])
    );
    assert_eq!(
        details["attempts"][0]["result"]["failures"][0]["reason"],
        reason
    );
    for action in ["pause", "continue", "stop"] {
        assert_business_error(
            call("control_bilibili_run", json!({"taskId":id,"action":action})).unwrap_err(),
            "该 B 站 频道采集任务未在运行",
        );
    }
    for cmd in [
        "bilibili_details",
        "bilibili_run_state",
        "control_bilibili_run",
    ] {
        for task_id in [json!(9_007_199_254_740_992_i64), json!("1"), json!(1.5)] {
            assert!(call(cmd, json!({"taskId":task_id,"action":"pause"})).is_err());
        }
    }
    assert!(call(
        "control_bilibili_run",
        json!({"taskId":id,"action":"resume"})
    )
    .is_err());
    assert!(call("bilibili_details", json!({"id":id})).is_err());
    assert_eq!(call("bilibili_history", json!({})).unwrap(), json!([task]));
}

#[test]
fn ipc_bilibili_profiles_and_external_links_reject_wrong_platform_without_side_effects() {
    let (dir, _app, view) = fixture();
    let call = |cmd, args| invoke_json(&view, cmd, args);
    assert_eq!(call("bilibili_avatars", json!({})).unwrap(), json!({}));
    assert!(call(
        "preview_bilibili_profile",
        json!({"url":"https://x.com/example"})
    )
    .is_err());
    let x = crate::services::account::follow(dir.path(), "https://x.com/example", "同名", "备注")
        .unwrap();
    assert!(call("refresh_bilibili_profile", json!({"id":x})).is_err());
    assert!(call(
        "refresh_bilibili_profile",
        json!({"id":9_007_199_254_740_992_i64})
    )
    .is_err());
    assert!(call("bilibili_channel_id", json!({"accountId":x})).is_err());
    let accounts = social_dao::repositories::account::Accounts::open(dir.path()).unwrap();
    let b = accounts
        .follow(
            &crate::models::account::Profile {
                platform: crate::models::account::Platform::Bilibili,
                handle: "123".into(),
                url: "https://space.bilibili.com/123".into(),
            },
            "张三",
            "",
            false,
        )
        .unwrap()
        .unwrap();
    accounts
        .save_bilibili_profile(b, "123", "新名字", Some("data:image/png;base64,AA=="))
        .unwrap();
    assert_eq!(
        call("bilibili_channel_id", json!({"accountId":b})).unwrap(),
        "123"
    );
    assert_eq!(
        call("bilibili_avatars", json!({})).unwrap(),
        json!({"123":"data:image/png;base64,AA=="})
    );
    for args in [
        json!({"bvid":"missing"}),
        json!({"bvid":MULTI,"part":0}),
        json!({"bvid":MULTI,"part":4}),
        json!({"bvid":MULTI,"part":1.5}),
    ] {
        assert!(call("open_bilibili_source", args).is_err());
    }
    for channel in ["0", "0123", "@123", "https://example.org", "123?t=2"] {
        assert!(call("open_bilibili_channel", json!({"channelId":channel})).is_err());
    }
    assert_eq!(
        call("list_follows", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(call("youtube_history", json!({})).unwrap(), json!([]));
}
