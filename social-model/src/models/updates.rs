use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettings {
    pub auto_check: bool,
    pub auto_download: bool,
    pub check_interval_hours: u32,
    pub ytd_auto_check: bool,
    pub ytd_auto_download: bool,
    pub ytd_check_interval_hours: u32,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            auto_check: true,
            auto_download: false,
            check_interval_hours: 6,
            ytd_auto_check: true,
            ytd_auto_download: false,
            ytd_check_interval_hours: 6,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
pub struct ReleaseNotes {
    pub version: String,
    pub notes: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum UpdateAction {
    Check,
    Download,
    Cancel,
    Install,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum UpdatePhase {
    Unchecked,
    Checking,
    Current,
    Available,
    Downloading,
    Ready,
    Installing,
    Failed,
}

#[derive(Clone, Debug, Serialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub settings: UpdateSettings,
    pub phase: UpdatePhase,
    pub latest: Option<String>,
    pub releases: Vec<ReleaseNotes>,
    pub percent: u8,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Package {
    pub filename: String,
    pub size: u64,
    pub url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub version: String,
    pub releases: Vec<ReleaseNotes>,
    pub platforms: std::collections::BTreeMap<String, Package>,
}
