use crate::{
    commands::DataRoot,
    db,
    services::{account, archive},
};
use serde_json::{json, Value};
use tauri::{
    ipc::{CallbackFn, InvokeResponseBody},
    test,
    webview::InvokeRequest,
    WebviewWindow, WebviewWindowBuilder,
};

mod accounts;
mod batch;
mod bilibili;
mod collection;
mod library;
mod response;
mod short_post_library;
mod youtube;
#[cfg(unix)]
mod ytd;

fn invoke(
    view: &WebviewWindow<test::MockRuntime>,
    command: &str,
    args: Value,
) -> Result<InvokeResponseBody, Value> {
    test::get_ipc_response(
        view,
        InvokeRequest {
            cmd: command.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: "tauri://localhost".parse().unwrap(),
            body: tauri::ipc::InvokeBody::Json(args),
            headers: Default::default(),
            invoke_key: test::INVOKE_KEY.to_string(),
        },
    )
}

fn invoke_json(
    view: &WebviewWindow<test::MockRuntime>,
    command: &str,
    args: Value,
) -> Result<Value, Value> {
    invoke(view, command, args).map(|body| {
        let response = body.deserialize::<Value>().unwrap();
        let data = response.get("data").expect("missing data key");
        assert_eq!(
            response,
            json!({"code":200,"message":"操作成功","data":data,"extendData":null}),
            "{command}"
        );
        data.clone()
    })
}

fn assert_business_error(response: Value, message: &str) {
    assert_eq!(
        response,
        json!({"code":500,"message":message,"data":null,"extendData":null})
    );
}

// The Node entry point supplies a fresh temporary directory. `cargo test` by
// itself must never rewrite the checked-in bindings.
pub(super) fn export(builder: tauri_specta::Builder<tauri::Wry>, typed: &[&str], legacy: &[&str]) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = std::env::var_os("DESKTOP_IPC_EXPORT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| tmp.path().to_owned());
    builder
        .export(response::CheckedTypescript, dir.join("commands.ts"))
        .unwrap();
    let registry = json!({"typed":typed,"legacy":legacy,"raw":response::RAW_COMMANDS});
    std::fs::write(dir.join("registry.json"), registry.to_string()).unwrap();
}

#[test]
fn ipc_harnesses_use_only_injected_roots_and_saved_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let env = crate::models::harness::HarnessEnv::isolated(dir.path().join("home"));
    std::fs::create_dir_all(&env.codex_home).unwrap();
    std::fs::create_dir_all(&env.pi_agent_dir).unwrap();
    let app = crate::mock_ipc()
        .manage(env)
        .manage(DataRoot(dir.path().to_owned()))
        .manage(tauri::async_runtime::block_on(
            social_api::ApiServerHandle::startup(dir.path().to_owned()),
        ))
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |cmd, args| invoke_json(&view, cmd, args);
    let overview = call("harness_status", json!({})).unwrap();
    assert_eq!(overview["ready"], false);
    assert_eq!(overview["serviceRunning"], false);
    assert_eq!(overview["targetUrl"], "http://127.0.0.1:18321/mcp");
    assert_eq!(overview["items"].as_array().unwrap().len(), 5);
    assert_eq!(overview["items"][4]["kind"], "claude_code");
    assert_eq!(overview["items"][4]["status"], "not_installed");
    assert!(call("sync_harness", json!({"harness":"unknown"})).is_err());
    assert!(call("remove_harness", json!({"kind":"codex"})).is_err());
    assert_eq!(
        call("sync_all_harnesses", json!({})).unwrap_err()["code"],
        500
    );
    let token = "test-ipc-secret-1234";
    call(
        "save_api_service_settings",
        json!({"request":{"enabled":false,"host":"::","port":18321,"token":token}}),
    )
    .unwrap();
    let item = call("sync_harness", json!({"harness":"codex"})).unwrap();
    assert_eq!(item["status"], "synced");
    assert_eq!(item["mcpSynced"], true);
    assert_eq!(item["skillSynced"], true);
    assert_eq!(item.get("error"), Some(&Value::Null));
    assert!(!item.to_string().contains(token));
    let all = call("sync_all_harnesses", json!({})).unwrap();
    assert_eq!(all["updated"], 1);
    assert_eq!(all["failed"], 0);
    assert!(!all.to_string().contains(token));
    let removed = call("remove_harness", json!({"harness":"pi"})).unwrap();
    assert_eq!(removed["status"], "not_configured");
    let after = call("harness_status", json!({})).unwrap();
    assert_eq!(after["targetUrl"], "http://[::1]:18321/mcp");
    assert_eq!(after["ready"], true);
    assert!(!after.to_string().contains(token));
}

#[test]
fn ipc_startup_settings_inject_environment_and_reject_test_writes() {
    crate::RuntimeConfig::init(crate::Runtime::Test).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = crate::mock_ipc()
        .manage(crate::models::startup::StartupEnv::isolated(
            dir.path().to_owned(),
            None,
        ))
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let availability = if cfg!(target_os = "linux") {
        "non_release"
    } else {
        "unsupported_platform"
    };
    assert_eq!(
        invoke_json(&view, "startup_settings", json!({})).unwrap(),
        json!({"availability":availability,"autoStart":false,"startMinimized":false})
    );
    let save = |args| invoke_json(&view, "update_startup_settings", args);
    let request = json!({"autoStart":true,"startMinimized":false});
    assert!(save(request.clone()).is_err());
    assert_eq!(save(json!({"request":request})).unwrap_err()["code"], 500);
    assert!(!dir.path().join("autostart").exists());
}

// 更新请求为 {request:{closeToTray:boolean,floatYoutubePlayback:boolean}}，两项必填。
// 读取和保存返回完整快照，无事件。Service 通过独立数据目录读写，保存成功才更新托盘策略。
#[test]
fn ipc_window_settings_publish_only_successful_saves() {
    use crate::commands::WindowClosePolicy;
    use std::sync::atomic::Ordering;
    let dir = tempfile::tempdir().unwrap();
    let policy = WindowClosePolicy::default();
    let live = policy.close_to_tray.clone();
    let app = crate::mock_ipc()
        .manage(DataRoot(dir.path().to_owned()))
        .manage(policy)
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let read = || invoke_json(&view, "window_settings", json!({}));
    let save = |args| invoke_json(&view, "update_window_settings", args);
    assert_eq!(
        read().unwrap(),
        json!({"closeToTray":false,"floatYoutubePlayback":true})
    );
    assert!(save(json!({"closeToTray":true,"floatYoutubePlayback":false})).is_err());
    assert!(save(json!({"request":{"closeToTray":true}})).is_err());
    assert!(save(json!({"request":{"closeToTray":true,"floatYoutubePlayback":null}})).is_err());
    for (tray, float) in [(true, true), (true, false), (false, false), (true, false)] {
        let request = json!({"closeToTray":tray,"floatYoutubePlayback":float});
        assert_eq!(save(json!({"request":request})).unwrap(), request);
        assert_eq!(live.load(Ordering::Acquire), tray);
        assert_eq!(read().unwrap(), request);
    }
    let path = dir.path().join("window.json");
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert_eq!(read().unwrap_err()["code"], 500);
    assert_eq!(
        save(json!({"request":{"closeToTray":false,"floatYoutubePlayback":true}})).unwrap_err()
            ["code"],
        500
    );
    assert!(live.load(Ordering::Acquire));
}

// 系统设置 → 同名 Command → Updater；只读快照，无事件。百分比 0..100，
// 未检查时 latest 为空，releases 为高于当前的降序版本。六个设置字段必须同时提交，两个间隔为 u32 正整数小时。
// check/download 单任务，cancel 回到可下载；install 仅正式版 Ubuntu x64 可用。
// 业务拒绝走统一错误；下载和检查异步失败写入快照，不自动重试下载。
#[test]
fn ipc_update_settings_and_actions() {
    let dir = tempfile::tempdir().unwrap();
    let app = crate::mock_ipc()
        .manage(std::sync::Arc::new(
            crate::services::ytd::YtdManager::default(),
        ))
        .manage(crate::services::updates::Updater::new(
            dir.path().into(),
            dir.path().join("cache"),
            "0.1.0",
            false,
        ))
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let read = || invoke_json(&view, "update_status", json!({})).unwrap();
    assert_eq!(
        read(),
        json!({"settings":{"autoCheck":true,"autoDownload":false,"checkIntervalHours":6,"ytdAutoCheck":true,"ytdAutoDownload":false,"ytdCheckIntervalHours":6},"phase":"unchecked","latest":null,"releases":[],"percent":0,"error":null})
    );
    let request = json!({"autoCheck":false,"autoDownload":true,"checkIntervalHours":1,"ytdAutoCheck":false,"ytdAutoDownload":false,"ytdCheckIntervalHours":12});
    assert!(
        invoke_json(&view, "configure_updates", json!({"request":request}))
            .unwrap()
            .is_null()
    );
    assert_eq!(read()["settings"], request);
    let saved = std::fs::read(dir.path().join("updates.json")).unwrap();
    for field in ["checkIntervalHours", "ytdCheckIntervalHours"] {
        for invalid in [
            json!(0),
            json!(-1),
            json!(1.5),
            json!(4294967296_u64),
            Value::Null,
        ] {
            let mut bad = request.clone();
            bad[field] = invalid;
            assert!(invoke_json(&view, "configure_updates", json!({"request":bad})).is_err());
            assert_eq!(read()["settings"], request);
            assert_eq!(
                std::fs::read(dir.path().join("updates.json")).unwrap(),
                saved
            );
        }
    }
    assert!(invoke_json(
        &view,
        "configure_updates",
        json!({"request":{"autoCheck":null}})
    )
    .is_err());
    for action in ["download", "install", "cancel", "unknown"] {
        assert!(invoke_json(&view, "run_update", json!({"action":action})).is_err());
    }
}

#[test]
fn ipc_sync_settings_require_positive_integers_and_save_both_values() {
    let dir = tempfile::tempdir().unwrap();
    let app = crate::mock_ipc()
        .manage(DataRoot(dir.path().to_owned()))
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let read = || invoke_json(&view, "sync_settings", json!({})).unwrap();
    let save = |request| invoke_json(&view, "update_sync_settings", json!({"request":request}));
    assert_eq!(
        read(),
        json!({"articleTimeoutSeconds":240,"videoMaxMiB":32})
    );
    let custom = json!({"articleTimeoutSeconds":450,"videoMaxMiB":96});
    assert_eq!(save(custom.clone()).unwrap(), custom);
    assert_eq!(read(), custom);
    assert!(invoke_json(&view, "update_sync_settings", custom.clone()).is_err());
    assert!(save(json!({"articleTimeoutSeconds":10})).is_err());
    for field in ["articleTimeoutSeconds", "videoMaxMiB"] {
        for value in [
            json!(null),
            json!(-1),
            json!(1.5),
            json!("2"),
            json!(4_294_967_296_u64),
        ] {
            let mut invalid = custom.clone();
            invalid[field] = value;
            assert!(save(invalid).is_err());
        }
        let mut zero = custom.clone();
        zero[field] = json!(0);
        assert_eq!(save(zero).unwrap_err()["code"], 500);
        assert_eq!(read(), custom);
    }
    assert_eq!(
        serde_json::from_slice::<Value>(&std::fs::read(dir.path().join("sync.json")).unwrap())
            .unwrap(),
        custom
    );
}

#[test]
fn ipc_api_service_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let app = crate::mock_ipc()
        .manage(tauri::async_runtime::block_on(
            social_api::ApiServerHandle::startup(dir.path().to_owned()),
        ))
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let read = || invoke_json(&view, "api_service_state", json!({})).unwrap();
    let save = |args| invoke_json(&view, "save_api_service_settings", args);
    let before = read();
    assert_eq!(
        before,
        json!({"config":{"enabled":false,"host":"0.0.0.0","port":18321,"token":""},"status":"stopped","listeningAddr":null,"error":null})
    );
    assert!(save(before["config"].clone()).is_err());
    assert!(save(json!({"request":{"enabled":false}})).is_err());
    let mut request = json!({"enabled":true,"host":"127.0.0.1","port":1024,"token":""});
    assert_eq!(save(json!({"request":request})).unwrap_err()["code"], 500);
    assert_eq!(read(), before);
    request["enabled"] = json!(false);
    let saved = save(json!({"request":request})).unwrap();
    assert_eq!(saved["config"], request);
    assert_eq!(read(), saved);
}

#[test]
fn ipc_metrics_round_trip() {
    let _serial = archive::JOB_TEST.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let app = crate::mock_ipc()
        .manage(DataRoot(data.to_owned()))
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |command, args| invoke_json(&view, command, args);
    let args = json!({"id":"103"});
    for command in ["metric_history", "sync_metrics"] {
        let err = call(command, json!({"articleId":"103"})).unwrap_err();
        assert!(err.as_str().unwrap().contains("id"), "{err}");
        assert!(call(command, json!({"id":103})).is_err());
    }
    assert_eq!(
        call("metric_history", args.clone()).unwrap(),
        json!({"rows":[],"latest":[null,null,null,null,null]})
    );
    assert_business_error(
        call("sync_metrics", args.clone()).unwrap_err(),
        "文章不存在",
    );

    // Use a loopback CDP fixture, never a configured browser or the daily library.
    let author = account::follow(data, "https://x.com/example", "", "").unwrap();
    let url = "https://x.com/example/status/103";
    let db = db::open(data).unwrap();
    db.execute("INSERT INTO articles(article_id,source_url,author_handle,author_name,title,body,content_state,archive_root,relative_dir) VALUES('103',?1,'@example','示例','已有文章','正文','full','根目录','103')", [url]).unwrap();
    let listener = archive::mock_browser(data).unwrap();
    let server = std::thread::spawn(move || {
        archive::serve_tab(
            &listener,
            url,
            json!({"url":url,"metrics":{"浏览":"1.2K","点赞":0,"收藏":2,"回复":3,"转帖":4}}),
        );
    });
    let result = call("sync_metrics", args.clone()).unwrap();
    server.join().unwrap();
    let at = result["rows"][0]["at"].as_i64().unwrap();
    assert_eq!(
        result,
        json!({
            "rows":[{"at":at,"values":["1.2K","0","2","3","4"]}],
            "latest":[["1.2K",at],["0",at],["2",at],["3",at],["4",at]]
        })
    );
    account::set_collection_enabled(data, author, false).unwrap();
    assert!(call("sync_metrics", args.clone()).is_err());
    assert_eq!(call("metric_history", args).unwrap(), result);
    let count = db
        .query_row("SELECT count(*) FROM metric_snapshots", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap();
    assert_eq!(count, 1);
}
