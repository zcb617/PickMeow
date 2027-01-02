use super::*;
#[cfg(unix)]
use crate::platforms::ytd::{Invocations, Operation, YtdPolicy};
#[cfg(unix)]
use serde_json::{json, Value};
#[cfg(unix)]
use std::{fs, path::Path, sync::Arc, time::Duration};

#[test]
fn recommended_version_is_valid_and_not_below_the_minimum() {
    assert!(
        super::super::version::parse(RECOMMENDED_YTD_VERSION).unwrap()
            >= super::super::version::parse(MIN_YTD_VERSION).unwrap()
    );
    for invalid in ["0.03.4", "0.3", "0.3.4.1", "v0.3.4", "-1.3.4"] {
        assert!(super::super::version::parse(invalid).is_err());
    }
}

#[cfg(unix)]
fn fixture() -> (tempfile::TempDir, Arc<YtdManager>, Arc<Invocations>) {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let executable = root.path().join("ytd");
    fs::write(&executable, "#!/usr/bin/env python3\nimport json,sys,pathlib,time\np=pathlib.Path(__file__).parent\ncmd='version' if sys.argv[1]=='version' else ('check' if '--check' in sys.argv else 'update')\nwith (p/'calls').open('a') as f: f.write(cmd+'\\n')\nif (p/('hold-'+cmd)).exists():\n (p/'started').touch()\n while (p/('hold-'+cmd)).exists(): time.sleep(.01)\nif cmd=='update' and (p/'after.json').exists(): (p/'version.json').write_text((p/'after.json').read_text())\nout=json.loads((p/(cmd+'.json')).read_text())\nprint(json.dumps(out))\nsys.exit(0 if out['ok'] else 1)\n").unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir(root.path().join("scratch")).unwrap();
    save(root.path(), "version", version_info("0.3.4", "deb", 1));
    save(
        root.path(),
        "check",
        json!({"ok":true,"data":{"distribution":"deb","current":"0.3.4","current_revision":0,"latest":RECOMMENDED_YTD_VERSION,"latest_revision":3,"available":true}}),
    );
    save(
        root.path(),
        "update",
        json!({"ok":true,"data":{"updated":true,"message":"已更新"}}),
    );
    let invocations = Arc::new(Invocations::default());
    let manager = Arc::new(YtdManager::new(Cli {
        executable,
        temp_root: root.path().join("scratch"),
        invocations: invocations.clone(),
        policy: YtdPolicy::default(),
    }));
    (root, manager, invocations)
}

#[cfg(unix)]
fn version_info(version: &str, distribution: &str, api: u32) -> Value {
    json!({"ok":true,"data":{"version":version,"revision":3,"api_version":api,"distribution":distribution}})
}

#[cfg(unix)]
fn save(root: &Path, command: &str, output: Value) {
    fs::write(root.join(format!("{command}.json")), output.to_string()).unwrap();
}

#[cfg(unix)]
fn remote(message: &str) -> Value {
    json!({"ok":false,"error":{"code":"EXECUTION_FAILED","message":message}})
}

#[cfg(unix)]
#[tokio::test]
async fn all_five_compatibility_states_and_invalid_versions() {
    let (root, manager, _) = fixture();
    assert_eq!(manager.status().compatibility, Compatibility::Unknown);
    for (version, api, expected) in [
        ("0.3.3", 1, Compatibility::Incompatible),
        ("0.3.4", 2, Compatibility::Incompatible),
        ("0.03.4", 1, Compatibility::Incompatible),
        ("0.3.4", 1, Compatibility::UpdateRecommended),
        (RECOMMENDED_YTD_VERSION, 1, Compatibility::Compatible),
        ("999.0.0", 1, Compatibility::Compatible),
    ] {
        save(root.path(), "version", version_info(version, "deb", api));
        assert_eq!(manager.probe_local().await.compatibility, expected);
    }
    let saved_executable = root.path().join("saved-ytd");
    fs::rename(&manager.cli.executable, &saved_executable).unwrap();
    let missing = manager.probe_local().await;
    assert_eq!(missing.compatibility, Compatibility::Missing);
    assert!(missing.installed_version.is_none());
    assert!(missing.distribution.is_none());
    assert!(!missing.can_self_update);
    assert_eq!(manager.check_update().await.unwrap().phase, Phase::Idle);
    assert!(manager
        .update()
        .await
        .unwrap_err()
        .to_string()
        .contains("先手动安装"));
    fs::rename(saved_executable, &manager.cli.executable).unwrap();
    let restored = manager.probe_local().await;
    assert_eq!(restored.compatibility, Compatibility::Compatible);
    assert!(restored.message.is_none());
    assert_eq!(restored.phase, Phase::Idle);
}

#[cfg(unix)]
#[tokio::test]
async fn source_and_unknown_distributions_are_rejected_server_side() {
    for (dist, message) in [
        ("source", "源码版不支持直接更新"),
        ("custom", "安装方式不支持自动更新"),
    ] {
        let (root, manager, _) = fixture();
        save(
            root.path(),
            "version",
            version_info(RECOMMENDED_YTD_VERSION, dist, 1),
        );
        save(
            root.path(),
            "check",
            json!({"ok":true,"data":{"distribution":dist,"message":"来自 ytd 的提示"}}),
        );
        let status = manager.check_update().await.unwrap();
        assert!(!status.can_self_update);
        assert!(!status.update_available);
        assert_eq!(status.message.as_deref(), Some("来自 ytd 的提示"));
        assert!(manager
            .update()
            .await
            .unwrap_err()
            .to_string()
            .contains(message));
        assert!(!fs::read_to_string(root.path().join("calls"))
            .unwrap()
            .contains("update"));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn successful_update_reprobes_local_version_and_revision() {
    let (root, manager, _) = fixture();
    assert!(manager.check_update().await.unwrap().can_self_update);
    save(
        root.path(),
        "after",
        version_info(RECOMMENDED_YTD_VERSION, "deb", 1),
    );
    let status = manager.update().await.unwrap();
    assert_eq!(
        status.installed_version.as_deref(),
        Some(RECOMMENDED_YTD_VERSION)
    );
    assert_eq!(status.installed_revision, Some(3));
    assert_eq!(status.compatibility, Compatibility::Compatible);
    assert_eq!(status.phase, Phase::Current);
    assert!(!status.update_available);
    assert!(!status.can_self_update);
    assert_eq!(status.message.as_deref(), Some("已更新"));
    assert_eq!(
        fs::read_to_string(root.path().join("calls")).unwrap(),
        "version\ncheck\nupdate\nversion\n"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn network_failure_retains_local_and_known_remote_information() {
    let (root, manager, _) = fixture();
    let known = manager.check_update().await.unwrap();
    save(root.path(), "check", remote("网络无法连接"));
    let status = manager.check_update().await.unwrap();
    assert_eq!(status.installed_version, known.installed_version);
    assert_eq!(status.compatibility, known.compatibility);
    assert_eq!(status.latest_version, known.latest_version);
    assert_eq!(status.phase, Phase::Available);
    assert!(status.can_self_update);
    assert_eq!(status.error.as_deref(), Some("网络无法连接"));
    let (root, manager, _) = fixture();
    save(root.path(), "check", remote("离线"));
    let status = manager.check_update().await.unwrap();
    assert_eq!(status.phase, Phase::Failed);
    assert_eq!(status.installed_version.as_deref(), Some("0.3.4"));
    assert_eq!(status.compatibility, Compatibility::UpdateRecommended);
}

#[cfg(unix)]
#[tokio::test]
async fn remote_update_errors_are_passed_through_without_historical_special_cases() {
    let (root, manager, _) = fixture();
    manager.check_update().await.unwrap();
    for message in [
        "已取消安装",
        "未获得安装授权",
        "sudo 原始失败",
        "远程返回的错误",
    ] {
        save(root.path(), "update", remote(message));
        assert_eq!(manager.update().await.unwrap_err().to_string(), message);
        let status = manager.status();
        assert_eq!(status.error.as_deref(), Some(message));
        assert_eq!(status.phase, Phase::Available);
        assert_eq!(status.installed_version.as_deref(), Some("0.3.4"));
        assert!(status.can_self_update);
    }
}

#[cfg(unix)]
async fn started(root: &Path) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !root.join("started").exists() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn check_and_update_prevent_reentry_and_expose_busy_snapshots() {
    let (root, manager, _) = fixture();
    for command in ["check", "update"] {
        fs::write(root.path().join(format!("hold-{command}")), "").unwrap();
        let engine = manager.clone();
        let task = tokio::spawn(async move {
            if command == "check" {
                engine.check_update().await
            } else {
                engine.update().await
            }
        });
        started(root.path()).await;
        assert!(matches!(
            manager.status().phase,
            Phase::Checking | Phase::Updating
        ));
        assert!(!manager.status().can_self_update);
        assert_eq!(manager.check_update().await.unwrap_err().to_string(), BUSY);
        assert_eq!(manager.update().await.unwrap_err().to_string(), BUSY);
        manager.probe_local().await;
        assert!(matches!(
            manager.status().phase,
            Phase::Checking | Phase::Updating
        ));
        fs::remove_file(root.path().join(format!("hold-{command}"))).unwrap();
        task.await.unwrap().unwrap();
        fs::remove_file(root.path().join("started")).unwrap();
    }
}

#[cfg(unix)]
#[tokio::test]
async fn active_collection_blocks_update_and_service_keeps_available_state() {
    let (root, manager, invocations) = fixture();
    manager.check_update().await.unwrap();
    let cli = Cli {
        executable: manager.cli.executable.clone(),
        temp_root: manager.cli.temp_root.clone(),
        invocations,
        policy: YtdPolicy::default(),
    };
    // The fixture maps info to update; hold it after the business guard is acquired.
    fs::write(root.path().join("hold-update"), "").unwrap();
    let task = tokio::spawn(async move { cli.invoke::<Value>(Operation::Info("synthetic")).await });
    started(root.path()).await;
    assert_eq!(
        manager.update().await.unwrap_err().to_string(),
        "当前有视频采集或转写任务正在运行，请等待完成后再更新 ytd"
    );
    assert_eq!(manager.status().phase, Phase::Available);
    fs::remove_file(root.path().join("hold-update")).unwrap();
    task.await.unwrap().unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn tar_distribution_uses_server_eligibility_and_noop_update_preserves_available() {
    let (root, manager, _) = fixture();
    save(root.path(), "version", version_info("0.3.4", "tar.gz", 1));
    let local = manager.probe_local().await;
    assert_eq!(local.phase, Phase::Idle);
    assert_eq!(local.distribution, Some(Distribution::TarGz));
    assert!(local.latest_version.is_none());
    assert!(!local.can_self_update);
    assert_eq!(
        manager.update().await.unwrap_err().to_string(),
        "请先检查 ytd 更新"
    );
    save(
        root.path(),
        "check",
        json!({"ok":true,"data":{"distribution":"tar.gz","latest":RECOMMENDED_YTD_VERSION,"available":true}}),
    );
    assert!(manager.check_update().await.unwrap().can_self_update);
    save(
        root.path(),
        "update",
        json!({"ok":true,"data":{"updated":false,"message":"没有执行更新"}}),
    );
    let unchanged = manager.update().await.unwrap();
    assert_eq!(unchanged.phase, Phase::Available);
    assert_eq!(unchanged.installed_version.as_deref(), Some("0.3.4"));
    assert_eq!(unchanged.message.as_deref(), Some("没有执行更新"));
    assert!(unchanged.can_self_update);
}

#[cfg(unix)]
#[tokio::test]
async fn local_probe_clears_update_only_after_version_and_revision_catch_up() {
    let (root, manager, _) = fixture();
    manager.check_update().await.unwrap();
    let mut info = version_info(RECOMMENDED_YTD_VERSION, "deb", 1);
    info["data"]["revision"] = json!(2);
    save(root.path(), "version", info);
    assert!(manager.probe_local().await.update_available);
    save(
        root.path(),
        "version",
        version_info(RECOMMENDED_YTD_VERSION, "deb", 1),
    );
    let status = manager.probe_local().await;
    assert!(!status.update_available);
    assert_eq!(status.phase, Phase::Current);
}
