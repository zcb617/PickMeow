use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    X,
    Youtube,
    Bilibili,
}

impl Platform {
    pub fn key(self) -> &'static str {
        match self {
            Self::X => "x",
            Self::Youtube => "youtube",
            Self::Bilibili => "bilibili",
        }
    }
}

#[derive(Debug, Serialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
pub struct Profile {
    pub platform: Platform,
    pub handle: String,
    pub url: String,
}

#[derive(Debug, Serialize)]
pub struct Follow {
    pub id: i64,
    #[serde(flatten)]
    pub profile: Profile,
    pub name: String,
    pub notes: String,
    pub enabled: bool,
    /// Local library identity only; not evidence for binding a channel during collection.
    pub youtube_archive_id: Option<String>,
}
