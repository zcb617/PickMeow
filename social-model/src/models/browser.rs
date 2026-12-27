use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum Browser {
    Local,
    Docker,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub active: Browser,
    pub local_url: String,
    pub docker_url: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            active: Browser::Local,
            local_url: "http://127.0.0.1:9222".into(),
            docker_url: String::new(),
        }
    }
}
