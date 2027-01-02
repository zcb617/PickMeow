use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum YtdCompatibility {
    Unknown,
    Missing,
    Incompatible,
    UpdateRecommended,
    Compatible,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum YtdDistribution {
    Deb,
    TarGz,
    Source,
    Unknown,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum YtdUpdatePhase {
    Idle,
    Checking,
    Current,
    Available,
    Updating,
    Failed,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct YtdStatus {
    pub required_api_version: u32,
    pub min_version: String,
    pub recommended_version: String,
    pub installed_version: Option<String>,
    pub installed_revision: Option<u32>,
    pub installed_api_version: Option<u32>,
    pub distribution: Option<YtdDistribution>,
    pub compatibility: YtdCompatibility,
    pub phase: YtdUpdatePhase,
    pub latest_version: Option<String>,
    pub latest_revision: Option<u32>,
    pub update_available: bool,
    pub can_self_update: bool,
    pub message: Option<String>,
    pub error: Option<String>,
}
