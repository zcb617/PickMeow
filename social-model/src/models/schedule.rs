use chrono::{DateTime, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
pub enum CollectionKind {
    #[serde(rename = "Articles")]
    Articles,
    #[serde(rename = "post")]
    Post,
}

fn default_scope() -> Vec<CollectionKind> {
    vec![CollectionKind::Articles, CollectionKind::Post]
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum PostIntervalUnit {
    Minutes,
    Hours,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
pub struct PostPlan {
    pub enabled: bool,
    pub interval: u32,
    pub unit: PostIntervalUnit,
}

impl Default for PostPlan {
    fn default() -> Self {
        Self {
            enabled: false,
            interval: 1,
            unit: PostIntervalUnit::Hours,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
pub struct Plan {
    pub enabled: bool,
    pub times: Vec<String>,
    #[serde(default = "default_scope")]
    pub scope: Vec<CollectionKind>,
    #[serde(default)]
    pub post: PostPlan,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            enabled: false,
            times: Vec::new(),
            scope: default_scope(),
            post: PostPlan::default(),
        }
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
pub struct CollectionSettings {
    pub settings: super::browser::Settings,
    pub plan: Plan,
}

// Only the service advances these cursors. They are never accepted from the UI.
#[derive(Default, Serialize, Deserialize)]
pub struct Schedule {
    #[serde(flatten)]
    pub plan: Plan,
    pub through: Option<NaiveDateTime>,
    // Activation time or last claimed interval boundary, in UTC rather than local wall time.
    pub post_through: Option<DateTime<Utc>>,
}
