use crate::{
    models::{
        browser::{Browser, Settings},
        ImportResult,
    },
    services::browser::load,
};
use std::fs;
fn save(dir: &std::path::Path, settings: Settings) -> ImportResult<()> {
    crate::services::schedule::save(dir, settings, Default::default())
}

#[test]
fn settings_roundtrip_and_invalid_edits_preserve_previous_file() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    assert_eq!(load(dir)?, Settings::default());
    assert!(!dir.join("browser.json").exists());
    let settings = Settings {
        active: Browser::Docker,
        local_url: "http://localhost:9411".into(),
        docker_url: "http://127.0.0.1:9223/".into(),
    };
    save(dir, settings)?;
    let saved = load(dir)?;
    assert_eq!(saved.active, Browser::Docker);
    assert_eq!(saved.local_url, "http://localhost:9411");
    assert_eq!(saved.docker_url, "http://127.0.0.1:9223/");
    assert!(save(
        dir,
        Settings {
            docker_url: "not a URL".into(),
            ..Settings::default()
        }
    )
    .is_err());
    assert_eq!(load(dir)?, saved);
    save(dir, Settings::default())?;
    assert_eq!(load(dir)?, Settings::default());
    Ok(())
}

#[test]
fn legacy_relay_address_is_not_reused_on_host() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let file = dir.join("browser.json");
    let mut old = serde_json::json!({
        "active": "docker", "localUrl": "http://localhost:9411",
        "dockerUrl": "http://127.0.0.1:9222", "container": "relay"
    });
    fs::write(&file, old.to_string())?;
    let settings = load(dir)?;
    assert_eq!(settings.active, Browser::Docker);
    assert_eq!(settings.local_url, "http://localhost:9411");
    assert!(settings.docker_url.is_empty());
    assert!(save(dir, settings).is_err());
    old["container"] = "".into();
    fs::write(&file, old.to_string())?;
    assert_eq!(load(dir)?.docker_url, "http://127.0.0.1:9222");
    Ok(())
}
