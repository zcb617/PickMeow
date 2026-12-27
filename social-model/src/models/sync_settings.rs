use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncSettings {
    pub article_timeout_seconds: u32,
    #[serde(rename = "videoMaxMiB")]
    pub video_max_mib: u32,
}

impl Default for SyncSettings {
    fn default() -> Self {
        Self {
            article_timeout_seconds: 240,
            video_max_mib: 32,
        }
    }
}

impl SyncSettings {
    pub fn video_max_bytes(self) -> u64 {
        u64::from(self.video_max_mib) * 1024 * 1024
    }
}
