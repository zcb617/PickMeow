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

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
pub enum PostCollector {
    #[default]
    #[serde(rename = "fxembed")]
    FxEmbed,
    #[serde(rename = "xbrowser")]
    XBrowser,
}

const fn default_post_batch_size() -> u32 {
    20
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
pub struct PostPlan {
    pub enabled: bool,
    pub interval: u32,
    pub unit: PostIntervalUnit,
    #[serde(default)]
    pub collector: PostCollector,
    #[serde(rename = "batchSize", default = "default_post_batch_size")]
    pub batch_size: u32,
}

impl Default for PostPlan {
    fn default() -> Self {
        Self {
            enabled: false,
            interval: 1,
            unit: PostIntervalUnit::Hours,
            collector: PostCollector::default(),
            batch_size: default_post_batch_size(),
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct YoutubePlan {
    pub enabled: bool,
    pub times: Vec<String>,
    #[serde(default)]
    pub po_token: bool,
    #[serde(default)]
    pub use_gpu: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct BilibiliPlan {
    pub enabled: bool,
    pub times: Vec<String>,
    #[serde(default)]
    pub use_gpu: bool,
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
    #[serde(default)]
    pub youtube: YoutubePlan,
    #[serde(default)]
    pub bilibili: BilibiliPlan,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            enabled: false,
            times: Vec::new(),
            scope: default_scope(),
            post: PostPlan::default(),
            youtube: YoutubePlan::default(),
            bilibili: BilibiliPlan::default(),
        }
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
pub struct CollectionSettings {
    #[serde(rename = "cookieName", skip_serializing_if = "Option::is_none")]
    pub cookie_name: Option<String>,
    #[serde(rename = "bilibiliCookieName", skip_serializing_if = "Option::is_none")]
    pub bilibili_cookie_name: Option<String>,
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
    pub youtube_through: Option<NaiveDateTime>,
    pub bilibili_through: Option<NaiveDateTime>,
    // Selected by the native picker only, never part of a client-submitted Plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub youtube_cookies: Option<std::path::PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bilibili_cookies: Option<std::path::PathBuf>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bilibili_schedule_roundtrips_without_exposing_private_paths_in_plan() {
        let saved: Schedule = serde_json::from_value(serde_json::json!({
            "enabled":false,"times":[],
            "youtube":{"enabled":true,"times":["08:00"],"useGpu":true},
            "bilibili":{"enabled":true,"times":["09:00"],"useGpu":false},
            "bilibili_through":"2026-12-30T09:00:00",
            "bilibili_cookies":"/private/synthetic-cookies.txt"
        }))
        .unwrap();
        assert!(saved.plan.youtube.enabled);
        assert_eq!(saved.plan.bilibili.times, ["09:00"]);
        assert!(!saved.plan.bilibili.use_gpu);
        let serialized = serde_json::to_value(&saved).unwrap();
        let reopened: Schedule = serde_json::from_value(serialized).unwrap();
        assert_eq!(reopened.bilibili_through, saved.bilibili_through);
        assert_eq!(reopened.bilibili_cookies, saved.bilibili_cookies);
        let plan = serde_json::to_string(&reopened.plan).unwrap();
        assert!(!plan.contains("private"));
        assert!(!plan.contains("through"));
        assert_eq!(
            serde_json::to_string(&crate::models::account::Platform::Bilibili).unwrap(),
            "\"bilibili\""
        );
    }

    #[test]
    fn old_schedule_defaults_to_disabled_youtube_without_losing_article_progress() {
        let saved: Schedule = serde_json::from_str(
            r#"{"enabled":true,"times":["08:00"],"through":"2026-12-12T08:00:00"}"#,
        )
        .unwrap();
        assert_eq!(saved.plan.youtube, YoutubePlan::default());
        assert_eq!(saved.plan.bilibili, BilibiliPlan::default());
        assert!(saved.bilibili_through.is_none());
        assert!(saved.bilibili_cookies.is_none());
        assert!(saved.youtube_through.is_none());
        assert_eq!(saved.through.unwrap().to_string(), "2026-12-12 08:00:00");
        let config = serde_json::to_value(saved.plan).unwrap();
        assert_eq!(
            config["youtube"],
            serde_json::json!({"enabled":false,"times":[],"poToken":false,"useGpu":false})
        );
        assert!(config.get("youtube_through").is_none());
    }
}
