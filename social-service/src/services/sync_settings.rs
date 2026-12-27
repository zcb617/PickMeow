use crate::{
    models::{sync_settings::SyncSettings, ImportResult},
    repositories::sync_settings,
};
use std::path::Path;

fn validate(settings: SyncSettings) -> ImportResult<SyncSettings> {
    if settings.article_timeout_seconds == 0 {
        return Err("单篇文章同步超时时间必须为正整数".into());
    }
    if settings.video_max_mib == 0 {
        return Err("单个视频同步最大磁盘空间必须为正整数".into());
    }
    Ok(settings)
}

pub fn load(data: &Path) -> ImportResult<SyncSettings> {
    validate(sync_settings::load(data)?)
}

pub fn save(data: &Path, settings: SyncSettings) -> ImportResult<SyncSettings> {
    let settings = validate(settings)?;
    sync_settings::save(data, settings)?;
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn sync_settings_are_atomic_and_isolated_from_legacy_settings() -> ImportResult<()> {
        let temp = tempfile::tempdir()?;
        let data = temp.path().join("data");
        let other = temp.path().join("other");
        fs::create_dir(&data)?;
        let window = data.join("window.json");
        fs::write(&window, r#"{"closeToTray":true}"#)?;
        assert_eq!(load(&data)?, SyncSettings::default());
        assert!(!data.join("sync.json").exists());
        let custom = SyncSettings {
            article_timeout_seconds: 360,
            video_max_mib: 80,
        };
        assert_eq!(save(&data, custom)?, custom);
        assert_eq!(load(&data)?, custom);
        let original = data.join("sync.json");
        let before = fs::read(&original)?;
        assert!(save(
            &data,
            SyncSettings {
                video_max_mib: 0,
                ..custom
            }
        )
        .is_err());
        assert_eq!(fs::read(&original)?, before);
        let previous = temp.path().join("previous.json");
        fs::hard_link(&original, &previous)?;
        save(&data, SyncSettings::default())?;
        assert_eq!(fs::read(&previous)?, before);
        assert_eq!(load(&data)?, SyncSettings::default());
        assert_eq!(load(&other)?, SyncSettings::default());
        assert!(!other.exists());
        assert_eq!(fs::read_to_string(window)?, r#"{"closeToTray":true}"#);
        fs::write(&original, r#"{"articleTimeoutSeconds":3,"videoMaxMiB":0}"#)?;
        assert!(load(&data).is_err());
        assert_eq!(save(&data, custom)?, custom);
        assert_eq!(load(&data)?, custom);
        assert_eq!(
            SyncSettings {
                video_max_mib: u32::MAX,
                ..custom
            }
            .video_max_bytes(),
            u64::from(u32::MAX) * 1024 * 1024
        );
        Ok(())
    }
}
