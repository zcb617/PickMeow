use super::{version, ImportResult, Phase, UpdateAction, UpdateSettings, Updater};
use crate::services::{archive, short_post, youtube};
use std::time::Duration;
use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
};

fn serve(body: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 2048];
        let _ = stream.read(&mut request).unwrap();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .unwrap();
    });
    url
}
fn manifest(url: &str) -> String {
    serde_json::json!({"version":"0.2.10","releases":[
        {"version":"0.2.8","notes":"当前"}, {"version":"0.2.9","notes":"中间版本"},
        {"version":"0.2.10","notes":"最新"}],
        "platforms":{"linux-x86_64":{"filename":"social-desktop_0.2.10_amd64.deb","size":4,"url":url}}
    }).to_string()
}
async fn finished(updater: &Updater) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while updater.status().phase == Phase::Downloading {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn versions_and_failed_check_do_not_offer_downgrades() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let service = Updater::new(dir.path().into(), dir.path().join("cache"), "0.3.0", false);
    service.check(&serve(manifest("unused"))).await?;
    assert_eq!(service.status().phase, Phase::Current);
    assert!(service.status().releases.is_empty());
    assert!(service.run(UpdateAction::Download, || {}).await.is_err());
    service.check(&serve("not found".into())).await?;
    assert_eq!(service.status().phase, Phase::Failed);
    assert!(version("0.2.10")? > version("0.2.9")?);
    for invalid in ["1.2", "0.0.1-dev", "1.0.1/../x", "0.1.2.3"] {
        assert!(version(invalid).is_err());
    }
    Ok(())
}

#[tokio::test]
async fn automatic_download_survives_restart_and_upgrade_cleans_cache() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let cache = dir.path().join("cache");
    let open = |version| Updater::new(dir.path().into(), cache.clone(), version, false);
    let service = open("0.2.8");
    let settings = UpdateSettings {
        auto_check: false,
        auto_download: true,
        ..UpdateSettings::default()
    };
    service.configure(settings)?;
    service
        .check(&serve(manifest(&serve("data".into()))))
        .await?;
    finished(&service).await;
    let status = service.status();
    assert_eq!(status.phase, Phase::Ready);
    assert_eq!(status.percent, 100);
    assert_eq!(
        status
            .releases
            .iter()
            .map(|r| r.version.as_str())
            .collect::<Vec<_>>(),
        ["0.2.10", "0.2.9"]
    );
    let path = cache.join("social-desktop_0.2.10_amd64.deb");
    assert_eq!(fs::read(&path)?, b"data");
    let restored = open("0.2.8");
    assert_eq!(restored.status().settings, settings);
    assert_eq!(restored.status().phase, Phase::Ready);
    restored.check(&serve("offline".into())).await?;
    assert_eq!(restored.status().phase, Phase::Ready);
    assert!(restored
        .run(UpdateAction::Install, || panic!())
        .await
        .is_err());
    let current = open("0.2.10");
    assert!(!path.exists());
    assert_eq!(current.status().phase, Phase::Current);
    current.check(&serve(manifest("unused"))).await?;
    assert_eq!(current.status().phase, Phase::Current);
    Ok(())
}

#[tokio::test]
async fn cancel_inflight_download_removes_partial_and_allows_retry() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let service = Updater::new(dir.path().into(), dir.path().join("cache"), "0.2.8", false);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    service.check(&serve(manifest(&url))).await?;
    service.run(UpdateAction::Download, || {}).await?;
    let (_stream, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept()).await??;
    assert!(service.run(UpdateAction::Download, || {}).await.is_err());
    assert!(service.check(&url).await.is_err());
    service.run(UpdateAction::Cancel, || {}).await?;
    finished(&service).await;
    assert_eq!(service.status().phase, Phase::Available);
    assert_eq!(fs::read_dir(&service.cache)?.count(), 0);
    drop(listener);
    service.run(UpdateAction::Download, || {}).await?;
    finished(&service).await;
    assert!(service.status().error.is_some());
    assert_eq!(service.status().phase, Phase::Available);
    Ok(())
}

#[tokio::test]
async fn collection_does_not_block_installation() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path();
    let cache = path.join("cache");
    let service = Updater::new(path.into(), cache.clone(), "0.2.8", true);
    service
        .check(&serve(manifest(&serve("data".into()))))
        .await?;
    service.run(UpdateAction::Download, || {}).await?;
    finished(&service).await;

    let _serial = archive::JOB_TEST.lock().unwrap();
    let _article = archive::job_lock()?;
    let _post = short_post::try_lease(path)?.unwrap();
    let _video = youtube::try_lease(path)?.unwrap();
    assert_eq!(
        service.begin_install()?,
        cache.join("social-desktop_0.2.10_amd64.deb")
    );
    assert_eq!(service.status().phase, Phase::Installing);
    assert!(service.begin_install().is_err());
    Ok(())
}

#[test]
fn preferences_migrate_old_files_preserve_new_fields_and_reject_invalid_saves() -> ImportResult<()>
{
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("updates.json");
    let open = || Updater::new(dir.path().into(), dir.path().join("cache"), "0.2.8", false);
    for enabled in [false, true] {
        fs::write(
            &path,
            serde_json::json!({"autoCheck":enabled,"autoDownload":true}).to_string(),
        )?;
        let settings = open().status().settings;
        assert_eq!(settings.auto_check, enabled);
        assert!(settings.auto_download);
        assert_eq!(settings.ytd_auto_check, enabled);
        assert!(!settings.ytd_auto_download);
        assert_eq!(
            (
                settings.check_interval_hours,
                settings.ytd_check_interval_hours
            ),
            (6, 6)
        );
    }
    let service = open();
    let settings = UpdateSettings {
        auto_check: false,
        auto_download: true,
        check_interval_hours: 1,
        ytd_auto_check: true,
        ytd_auto_download: true,
        ytd_check_interval_hours: 12,
    };
    service.configure(settings)?;
    assert_eq!(open().status().settings, settings);
    let saved = fs::read(&path)?;
    for ytd in [false, true] {
        let mut invalid = settings;
        if ytd {
            invalid.ytd_check_interval_hours = 0;
        } else {
            invalid.check_interval_hours = 0;
        }
        assert!(service.configure(invalid).is_err());
        assert_eq!(service.status().settings, settings);
        assert_eq!(fs::read(&path)?, saved);
    }
    fs::remove_file(&path)?;
    fs::create_dir(&path)?;
    assert!(service.configure(UpdateSettings::default()).is_err());
    assert_eq!(service.status().settings, settings);
    fs::remove_dir(&path)?;
    for invalid in [
        "{",
        r#"{"autoCheck":false,"autoDownload":true,"checkIntervalHours":0}"#,
        r#"{"autoCheck":false,"autoDownload":true,"ytdCheckIntervalHours":-1}"#,
    ] {
        fs::write(&path, invalid)?;
        let status = open().status();
        assert_eq!(status.error.as_deref(), Some("读取更新设置失败"));
        assert!(!status.settings.auto_check && !status.settings.ytd_auto_check);
        assert_eq!(fs::read_to_string(&path)?, invalid);
    }
    Ok(())
}

#[test]
fn independent_deadlines_keep_startup_delay_and_reschedule_only_the_changed_target() {
    use super::{CheckPlan, Instant};
    let start = Instant::now();
    let mut settings = UpdateSettings {
        check_interval_hours: 1,
        ytd_check_interval_hours: 12,
        ..UpdateSettings::default()
    };
    let mut client = CheckPlan::new(settings, false, start);
    let mut ytd = CheckPlan::new(settings, true, start);
    let first = start + Duration::from_secs(30);
    assert_eq!(client.next, Some(first));
    assert_eq!(ytd.next, Some(first));
    settings.ytd_auto_check = false;
    ytd.configure(settings, start + Duration::from_secs(5));
    assert_eq!(ytd.next, Some(first));
    assert!(!ytd.enabled(settings));
    client.completed(first);
    ytd.completed(first);
    assert_eq!(client.next, Some(first + Duration::from_secs(3600)));
    assert_eq!(ytd.next, None);
    let changed = first + Duration::from_secs(50);
    settings.ytd_auto_check = true;
    ytd.configure(settings, changed);
    assert_eq!(client.next, Some(first + Duration::from_secs(3600)));
    assert_eq!(ytd.next, Some(changed + Duration::from_secs(12 * 3600)));
    let previous_ytd = ytd.next;
    settings.check_interval_hours = 2;
    settings.ytd_auto_download = true;
    client.configure(settings, changed);
    assert_eq!(client.next, Some(changed + Duration::from_secs(2 * 3600)));
    assert_eq!(ytd.next, previous_ytd);
    settings.auto_check = false;
    client.configure(settings, changed);
    assert_eq!(client.next, None);
    // u32 hours converts before multiplication; maximum representation remains valid.
    settings.ytd_check_interval_hours = u32::MAX;
    ytd.configure(settings, changed);
    assert_eq!(
        ytd.next,
        Some(changed + Duration::from_secs(u64::from(u32::MAX) * 3600))
    );
}

#[tokio::test]
async fn ytd_background_keeps_thirty_second_delay_and_stops_after_disable() -> ImportResult<()> {
    use crate::platforms::ytd::{Cli, YtdPolicy};
    use crate::services::ytd::YtdManager;
    use std::{os::unix::fs::PermissionsExt, sync::Arc};
    let dir = tempfile::tempdir()?;
    let executable = dir.path().join("ytd");
    fs::write(&executable, "#!/usr/bin/python3\nimport json,pathlib,sys\np=pathlib.Path(__file__).parent\nwith (p/'calls').open('a') as f:f.write(' '.join(sys.argv[1:])+'\\n')\nd={'version':'0.3.6','revision':1,'api_version':1,'distribution':'source'} if sys.argv[1]=='version' else {'available':False,'distribution':'source'}\nprint(json.dumps({'ok':True,'data':d}))\n")?;
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700))?;
    let ytd = Arc::new(YtdManager::new(Cli {
        executable,
        temp_root: dir.path().into(),
        invocations: Arc::default(),
        policy: YtdPolicy::default(),
    }));
    let service = Updater::new(dir.path().into(), dir.path().join("cache"), "0.2.8", false);
    service.configure(UpdateSettings {
        auto_check: false,
        ..UpdateSettings::default()
    })?;
    let updater = service.clone();
    let task = tokio::spawn(async move { updater.schedule_target(Some(ytd)).await });
    let start = std::time::Instant::now();
    tokio::time::sleep(Duration::from_secs(29)).await;
    assert!(!dir.path().join("calls").exists());
    tokio::time::timeout(Duration::from_secs(5), async {
        while !fs::read_to_string(dir.path().join("calls"))
            .unwrap_or_default()
            .contains("update --check --json")
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert!(start.elapsed() >= Duration::from_secs(30));
    let mut settings = service.status().settings;
    settings.ytd_auto_check = false;
    service.configure(settings)?;
    assert_eq!(service.status().phase, Phase::Unchecked);
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    Ok(())
}

#[test]
fn saved_timing_wakes_only_its_target_and_retains_the_effective_time() -> ImportResult<()> {
    use super::{CheckPlan, Instant};
    let dir = tempfile::tempdir()?;
    let service = Updater::new(dir.path().into(), dir.path().join("cache"), "0.2.8", false);
    let mut client_changes = service.settings_changed[0].subscribe();
    let mut ytd_changes = service.settings_changed[1].subscribe();
    let start = Instant::now();
    let mut plan = CheckPlan::new(service.status().settings, true, start);
    plan.completed(start + Duration::from_secs(30));
    let mut settings = service.status().settings;
    settings.ytd_check_interval_hours = 12;
    service.configure(settings)?;
    assert!(!client_changes.has_changed().unwrap());
    assert!(ytd_changes.has_changed().unwrap());
    let (saved, effective_at) = *ytd_changes.borrow_and_update();
    // Simulate receiving the change after an in-flight check finishes much later.
    plan.completed(effective_at + Duration::from_secs(90));
    plan.configure(saved, effective_at);
    assert_eq!(
        plan.next,
        Some(effective_at + Duration::from_secs(12 * 3600))
    );
    settings.auto_check = false;
    service.configure(settings)?;
    assert!(client_changes.has_changed().unwrap());
    assert!(!ytd_changes.has_changed().unwrap());
    client_changes.borrow_and_update();
    settings.ytd_auto_download = true;
    service.configure(settings)?;
    assert!(!client_changes.has_changed().unwrap());
    assert!(!ytd_changes.has_changed().unwrap());
    Ok(())
}
