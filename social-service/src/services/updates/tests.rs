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
