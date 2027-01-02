use super::article_format::ArticleFormatSegment;
use serde::Serialize;

#[derive(Default, PartialEq, Serialize)]
pub struct Article {
    pub id: String,
    pub url: String,
    pub handle: String,
    pub author: String,
    pub title: String,
    #[serde(skip)]
    pub body: String,
    pub excerpt: Option<String>,
    pub state: String,
    pub published_ms: Option<i64>,
    pub published: Option<String>,
    #[serde(skip)]
    pub root: String,
    #[serde(skip)]
    pub relative: String,
    pub blocks: Vec<Block>,
}

impl Article {
    // Notes and older observations may supplement but never downgrade a full article.
    pub fn may_replace(
        &self,
        previous: &Article,
        observed: Option<i64>,
        latest: Option<i64>,
    ) -> bool {
        previous.state == "excerpt"
            || (self.state != "excerpt"
                && observed >= latest
                && !(previous.state == "full" && self.state == "unverified"))
    }
}

#[derive(PartialEq, Serialize)]
pub struct Block {
    pub kind: String,
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<Vec<ArticleFormatSegment>>,
    #[serde(skip)]
    pub file: Option<String>,
    #[serde(skip)]
    pub url: Option<String>,
    pub missing: Option<String>,
    #[serde(skip)]
    pub online_video_url: Option<String>,
}

#[derive(Clone, Copy)]
pub enum VideoFormat {
    Mp4,
    Webm,
}

impl VideoFormat {
    pub const fn mime_type(self) -> &'static str {
        match self {
            Self::Mp4 => "video/mp4",
            Self::Webm => "video/webm",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum MediaSlot {
    Image(usize),
    Video(usize),
    Cover,
    Avatar,
}

pub struct MediaGap {
    pub slot: MediaSlot,
    pub stem: String,
    pub source: Option<String>,
    pub saved: Option<(String, String)>,
    pub reason: String,
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(tag = "phase", rename_all = "lowercase")]
pub enum RepairProgress {
    Connecting,
    Verifying,
    Downloading {
        done: usize,
        total: usize,
        failed: usize,
        item: String,
    },
    Saving {
        downloaded: usize,
        total: usize,
    },
}

#[derive(Serialize)]
pub struct MediaRepair {
    #[serde(skip)]
    pub restricted: bool,
    pub saved: usize,
    pub remaining: Vec<String>,
}

pub struct Snapshot {
    pub ms: i64,
    pub raw_time: String,
    pub values: [Option<i64>; 5],
    pub raw: String,
}

#[derive(Default, Clone, Serialize)]
pub struct Progress {
    pub total: usize,
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
    pub failed: usize,
}

#[derive(Default, Serialize)]
pub struct Report {
    pub root: String,
    #[serde(flatten)]
    pub counts: Progress,
    pub issues: Vec<String>,
}

#[derive(Serialize)]
pub struct Row {
    pub id: String,
    pub author: String,
    pub handle: String,
    pub title: String,
    pub published: Option<String>,
    pub state: String,
    pub missing: i64,
    pub managed: bool,
    pub views: Option<i64>,
    pub likes: Option<i64>,
    pub bookmarks: Option<i64>,
    pub replies: Option<i64>,
    pub reposts: Option<i64>,
    pub favorite: bool,
}

#[derive(Serialize)]
pub struct SearchHit {
    pub id: String,
    pub rank: usize,
    pub snippet: Option<Snippet>,
    pub author: Vec<Span>,
    pub title: Vec<Span>,
    pub handle: Vec<Span>,
}

#[derive(Serialize)]
pub struct Snippet {
    pub field: &'static str,
    pub before: String,
    pub matched: String,
    pub after: String,
}

// Half-open Unicode character positions, used with Array.from in Vue.
pub type Span = (usize, usize);

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
pub struct Account {
    pub handle: String,
    pub name: String,
    pub syllables: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ArticleVersion {
    pub version_id: i64,
    pub collected_ms: Option<i64>,
    pub is_latest: bool,
    pub state: String,
    pub missing: i64,
    pub managed: bool,
}

pub struct Resynced {
    pub id: String,
    pub version_id: i64,
    pub collected_ms: i64,
    pub missing: Vec<String>,
    pub restricted: bool,
    pub versions: Vec<ArticleVersion>,
    pub article: Article,
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
pub struct Collected {
    pub id: String,
    pub existing: bool,
    pub missing: Vec<String>,
    pub restricted: bool,
}

pub struct Target {
    pub id: String,
    pub handle: String,
    pub name: String,
    pub url: String,
}

#[derive(Clone, Serialize)]
pub struct AuthorProgress {
    pub phase: &'static str,
    pub found: usize,
    pub done: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum AuthorItemKind {
    Paywall,
    Failed,
    MissingMedia,
}

#[derive(Clone, Serialize, serde::Deserialize)]
pub struct AuthorReportItem {
    pub id: String,
    pub url: String,
    pub title: Option<String>,
    pub kind: AuthorItemKind,
    pub reason: String,
}

#[derive(Clone, Serialize, serde::Deserialize)]
pub struct AuthorReport {
    #[serde(default)]
    pub no_article_tab: bool,
    pub from: i64,
    pub to: i64,
    pub oldest: Option<i64>,
    pub found: usize,
    pub added: usize,
    pub existing: usize,
    #[serde(default)]
    pub skipped: usize,
    #[serde(default)]
    pub failed: usize,
    #[serde(default)]
    pub items: Vec<AuthorReportItem>,
    pub partial: usize,
    // Older attempts without a verified article index only know the article count.
    #[serde(default)]
    pub missing_items: Option<usize>,
    #[serde(skip)]
    pub missing_media: Vec<(String, usize)>,
    pub first: Option<String>,
    pub incomplete: Option<String>,
    #[serde(skip)]
    pub interruption: Option<Interruption>,
}

// Decisions must not depend on parsing user-facing platform error messages.
#[derive(Clone, Debug)]
pub enum Interruption {
    Pause(String),
    Skip(&'static str),
}

impl std::fmt::Display for Interruption {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Pause(reason) => f.write_str(reason),
            Self::Skip(reason) => f.write_str(reason),
        }
    }
}
impl std::error::Error for Interruption {}

pub fn filename(text: &str) -> String {
    let clean: String = text
        .chars()
        .take(50)
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    clean.trim_matches([' ', '.']).to_owned()
}
