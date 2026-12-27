use crate::models::sync_settings::SyncSettings;
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct SyncSettingsDto {
    pub article_timeout_seconds: u32,
    #[serde(rename = "videoMaxMiB")]
    pub video_max_mib: u32,
}

impl From<SyncSettings> for SyncSettingsDto {
    fn from(settings: SyncSettings) -> Self {
        Self {
            article_timeout_seconds: settings.article_timeout_seconds,
            video_max_mib: settings.video_max_mib,
        }
    }
}

impl From<SyncSettingsDto> for SyncSettings {
    fn from(settings: SyncSettingsDto) -> Self {
        Self {
            article_timeout_seconds: settings.article_timeout_seconds,
            video_max_mib: settings.video_max_mib,
        }
    }
}
