use serde::{Deserialize, Serialize};
mod x;
pub use x::{
    Comment, CommentPage, CommentQuery, MediaCount, QuotedPost, ReplyScan, ShortPostDetail,
    ShortPostImage, ShortPostMedia, ShortPostPage, ShortPostQuery, ShortPostReplies,
    ShortPostSummary, XAuthor, XMedia, XMetrics, XReplyTarget,
};

#[derive(Clone, PartialEq, Eq)]
pub struct ApiServiceConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub token: String,
}
impl Default for ApiServiceConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: "0.0.0.0".into(),
            port: 18321,
            token: String::new(),
        }
    }
}
#[derive(Clone)]
pub enum ApiServiceRuntime {
    Stopped,
    Running(String),
    Failed(String),
}

#[derive(Debug, PartialEq)]
pub enum QueryError {
    Invalid(&'static str),
    NotFound,
    MediaNotFound(&'static str),
    Unavailable(&'static str),
    Internal,
}
pub type QueryResult<T> = Result<T, QueryError>;
impl From<Box<dyn std::error::Error + Send + Sync>> for QueryError {
    fn from(_: Box<dyn std::error::Error + Send + Sync>) -> Self {
        Self::Internal
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AuthorQuery {
    pub q: Option<String>,
    pub only_with_articles: Option<bool>,
    pub only_with_content: Option<bool>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorSummary {
    pub platform: String,
    pub handle: String,
    pub author: String,
    pub following: bool,
    pub article_count: i64,
    pub short_post_count: i64,
    pub latest_published_ms: Option<i64>,
    pub latest_published: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArticleQuery {
    #[serde(default, deserialize_with = "author_terms")]
    pub author: Option<String>,
    #[serde(default, deserialize_with = "time_value")]
    pub from: Option<String>,
    #[serde(default, deserialize_with = "time_value")]
    pub to: Option<String>,
    pub title: Option<String>,
    pub q: Option<String>,
    pub state: Option<String>,
    pub favorite: Option<bool>,
    pub min_views: Option<i64>,
    pub min_likes: Option<i64>,
    pub min_bookmarks: Option<i64>,
    pub min_replies: Option<i64>,
    pub min_reposts: Option<i64>,
    pub sort: Option<String>,
    pub order: Option<String>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}
fn author_terms<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Terms {
        One(String),
        Many(Vec<String>),
    }
    Terms::deserialize(d).map(|v| {
        Some(match v {
            Terms::One(s) => s,
            Terms::Many(ss) => ss.join(","),
        })
    })
}
fn time_value<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Time {
        Text(String),
        Ms(i64),
    }
    Time::deserialize(d).map(|v| {
        Some(match v {
            Time::Text(s) => s,
            Time::Ms(n) => n.to_string(),
        })
    })
}
impl ArticleQuery {
    pub fn validate(&self) -> QueryResult<()> {
        if !matches!(
            self.state.as_deref(),
            None | Some("full" | "excerpt" | "unverified")
        ) {
            return Err(QueryError::Invalid("文章状态无效"));
        }
        if !matches!(
            self.sort.as_deref(),
            None | Some("published" | "views" | "likes" | "bookmarks" | "replies" | "reposts")
        ) {
            return Err(QueryError::Invalid("排序字段无效"));
        }
        if !matches!(self.order.as_deref(), None | Some("asc" | "desc")) {
            return Err(QueryError::Invalid("排序方向应为 asc 或 desc"));
        }
        if !(1..=100).contains(&self.limit.unwrap_or(20)) {
            return Err(QueryError::Invalid("limit 应为 1 至 100"));
        }
        Ok(())
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleSummary {
    pub id: String,
    pub source_url: String,
    pub author: String,
    pub handle: String,
    pub title: String,
    pub excerpt: Option<String>,
    pub state: String,
    pub published_ms: Option<i64>,
    pub published: Option<String>,
    pub favorite: bool,
}
#[derive(Serialize)]
pub struct ArticlePage {
    pub total: i64,
    pub limit: u32,
    pub offset: u32,
    pub items: Vec<ArticleSummary>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ArticleImageKind {
    Cover,
    Block,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleImageRef {
    pub kind: ArticleImageKind,
    pub position: Option<i64>,
    pub available: bool,
}
pub struct ArticleImage {
    pub article_id: String,
    pub kind: ArticleImageKind,
    pub position: Option<i64>,
    pub mime_type: &'static str,
    pub bytes: Vec<u8>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleVideoRef {
    pub position: i64,
    pub available: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleVideoInfo {
    pub article_id: String,
    pub position: i64,
    pub mime_type: &'static str,
    pub bytes: u64,
    pub duration_seconds: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub has_audio: bool,
}
pub struct ArticleVideoFrame {
    pub timestamp_seconds: f64,
    pub mime_type: &'static str,
    pub bytes: Vec<u8>,
}
pub struct ArticleVideoFrames {
    pub article_id: String,
    pub position: i64,
    pub duration_seconds: Option<f64>,
    pub frames: Vec<ArticleVideoFrame>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicBlock {
    pub position: i64,
    pub kind: String,
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available: Option<bool>,
}
pub struct ArticleContent {
    pub summary: ArticleSummary,
    pub collected_ms: Option<i64>,
    pub images: Vec<ArticleImageRef>,
    pub videos: Vec<ArticleVideoRef>,
    pub blocks: Vec<PublicBlock>,
    pub markdown: String,
}
pub struct ArticlesBatchResult {
    pub items: Vec<ArticleContent>,
    pub missing_ids: Vec<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleLatestMetrics {
    pub article_id: String,
    pub collected_ms: i64,
    pub collected_raw: String,
    pub views: Option<i64>,
    pub likes: Option<i64>,
    pub bookmarks: Option<i64>,
    pub replies: Option<i64>,
    pub reposts: Option<i64>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleMetricsEntry {
    pub article_id: String,
    pub found: bool,
    pub metrics: Option<ArticleLatestMetrics>,
}
