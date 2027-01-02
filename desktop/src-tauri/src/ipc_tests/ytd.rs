//! No input parameters or events. Status is read-only; check execution failures
//! are successful snapshots with error, while update/reentry refuse on code 500.
use super::*;
use crate::services::ytd::{YtdManager, RECOMMENDED_YTD_VERSION};
use social_service::platforms::ytd::{Cli, YtdPolicy};
use std::{fs, sync::Arc};

#[cfg(unix)]
fn fixture() -> (tempfile::TempDir, Arc<YtdManager>) {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let executable = root.path().join("ytd");
    fs::write(&executable, "#!/usr/bin/env python3\nimport pathlib,json,sys,time\np=pathlib.Path(__file__).parent\nif sys.argv[1]=='version':\n d={'version':(p/'version').read_text(),'revision':2,'api_version':1,'distribution':(p/'dist').read_text()}\nelse:\n if (p/'hold').exists():\n  (p/'started').touch()\n  while (p/'hold').exists(): time.sleep(.01)\n if (p/'fail').exists():\n  print(json.dumps({'ok':False,'error':{'code':'EXECUTION_FAILED','message':'已取消安装'}}));sys.exit(1)\n if '--check' in sys.argv: d={'latest':(p/'latest').read_text(),'latest_revision':2,'available':True}\n else:\n  (p/'version').write_text((p/'latest').read_text())\n  d={'updated':True,'message':'更新完成'}\nprint(json.dumps({'ok':True,'data':d}))\n").unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(root.path().join("version"), "0.3.4").unwrap();
    fs::write(root.path().join("latest"), RECOMMENDED_YTD_VERSION).unwrap();
    fs::write(root.path().join("dist"), "deb").unwrap();
    let engine = Arc::new(YtdManager::new(Cli {
        executable,
        temp_root: root.path().to_owned(),
        invocations: Arc::default(),
        policy: YtdPolicy::default(),
    }));
    (root, engine)
}

#[cfg(unix)]
#[test]
fn ipc_ytd_commands_publish_camel_case_snapshots_and_refresh_after_update() {
    let (root, manager) = fixture();
    let app = crate::mock_ipc()
        .manage(crate::services::updates::Updater::new(
            root.path().into(),
            root.path().join("cache"),
            "0.1.0",
            false,
        ))
        .manage(manager)
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let read = || invoke_json(&view, "ytd_status", json!({})).unwrap();
    let initial = read();
    assert_eq!(
        initial,
        json!({
            "requiredApiVersion":1,"minVersion":"0.3.4","recommendedVersion":RECOMMENDED_YTD_VERSION,
            "installedVersion":null,"installedRevision":null,"installedApiVersion":null,"distribution":null,
            "compatibility":"unknown","phase":"idle","latestVersion":null,"latestRevision":null,
            "updateAvailable":false,"canSelfUpdate":false,"message":null,"error":null,
        })
    );
    let checked = invoke_json(&view, "check_ytd_update", json!({})).unwrap();
    assert_eq!(checked["installedVersion"], "0.3.4");
    assert_eq!(checked["distribution"], "deb");
    assert_eq!(checked["phase"], "available");
    assert_eq!(checked["canSelfUpdate"], true);
    let updated = invoke_json(&view, "update_ytd", json!({})).unwrap();
    assert_eq!(updated["installedVersion"], RECOMMENDED_YTD_VERSION);
    assert_eq!(updated["installedRevision"], 2);
    assert_eq!(updated["phase"], "current");
    assert_eq!(updated["canSelfUpdate"], false);
    assert_eq!(updated["message"], "更新完成");
    assert_eq!(read(), updated);
}

#[cfg(unix)]
#[test]
fn ipc_ytd_network_failure_is_a_snapshot_but_update_failures_use_business_rejection() {
    let (root, manager) = fixture();
    let app = crate::mock_ipc()
        .manage(crate::services::updates::Updater::new(
            root.path().into(),
            root.path().join("cache"),
            "0.1.0",
            false,
        ))
        .manage(manager)
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    fs::write(root.path().join("fail"), "").unwrap();
    let failed = invoke_json(&view, "check_ytd_update", json!({})).unwrap();
    assert_eq!(failed["phase"], "failed");
    assert_eq!(failed["error"], "已取消安装");
    assert_eq!(failed["installedVersion"], "0.3.4");
    fs::remove_file(root.path().join("fail")).unwrap();
    invoke_json(&view, "check_ytd_update", json!({})).unwrap();
    fs::write(root.path().join("fail"), "").unwrap();
    assert_business_error(
        invoke_json(&view, "update_ytd", json!({})).unwrap_err(),
        "已取消安装",
    );
    assert_eq!(
        invoke_json(&view, "ytd_status", json!({})).unwrap()["phase"],
        "available"
    );
    fs::write(root.path().join("dist"), "source").unwrap();
    // Re-probe with check to ensure update does not trust stale frontend eligibility.
    fs::remove_file(root.path().join("fail")).unwrap();
    invoke_json(&view, "check_ytd_update", json!({})).unwrap();
    assert_business_error(
        invoke_json(&view, "update_ytd", json!({})).unwrap_err(),
        "源码版不支持直接更新，请在 ytd 仓库目录执行 git pull",
    );
    fs::remove_file(root.path().join("ytd")).unwrap();
    let missing = invoke_json(&view, "check_ytd_update", json!({})).unwrap();
    assert_eq!(missing["compatibility"], "missing");
    assert_eq!(missing["installedVersion"], Value::Null);
    assert_business_error(
        invoke_json(&view, "update_ytd", json!({})).unwrap_err(),
        "未检测到 ytd，请先手动安装",
    );
}

#[cfg(unix)]
#[test]
fn ipc_ytd_reentry_is_rejected_and_busy_status_stays_readable() {
    let (root, manager) = fixture();
    let app = crate::mock_ipc()
        .manage(crate::services::updates::Updater::new(
            root.path().into(),
            root.path().join("cache"),
            "0.1.0",
            false,
        ))
        .manage(manager.clone())
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    fs::write(root.path().join("hold"), "").unwrap();
    let task = tauri::async_runtime::spawn(async move { manager.check_update().await });
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !root.path().join("started").exists() {
        assert!(std::time::Instant::now() < end);
        std::thread::yield_now();
    }
    assert_eq!(
        invoke_json(&view, "ytd_status", json!({})).unwrap()["phase"],
        "checking"
    );
    for command in ["check_ytd_update", "update_ytd"] {
        assert_business_error(
            invoke_json(&view, command, json!({})).unwrap_err(),
            "已有 ytd 检查或更新正在执行",
        );
    }
    fs::remove_file(root.path().join("hold")).unwrap();
    tauri::async_runtime::block_on(task).unwrap().unwrap();
}
