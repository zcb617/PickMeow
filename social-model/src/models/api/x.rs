//! Public, path-free X short-post and comment contracts.
use super::{author_terms, time_value};
use serde::{Deserialize, Serialize};

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShortPostQuery {
    #[serde(default, deserialize_with = "author_terms")]
    pub author: Option<String>,
    pub include_reposts: Option<bool>,
    #[serde(default, deserialize_with = "time_value")]
    pub from: Option<String>,
    #[serde(default, deserialize_with = "time_value")]
    pub to: Option<String>,
    pub q: Option<String>,
    pub has_quote: Option<bool>,
    pub favorite: Option<bool>,
    pub min_views: Option<u64>,
    pub min_likes: Option<u64>,
    pub min_bookmarks: Option<u64>,
    pub min_replies: Option<u64>,
    pub min_reposts: Option<u64>,
    pub min_quotes: Option<u64>,
    pub sort: Option<String>,
    pub order: Option<String>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommentQuery {
    pub id: String,
    pub q: Option<String>,
    #[serde(default, deserialize_with = "author_terms")]
    pub author: Option<String>,
    pub author_only: Option<bool>,
    pub direct_only: Option<bool>,
    pub min_likes: Option<u64>,
    pub sort: Option<String>,
    pub order: Option<String>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}
#[derive(Serialize)]
pub struct XAuthor {
    pub handle: String,
    pub name: String,
}
#[derive(Serialize)]
pub struct XMetrics {
    pub views: Option<String>,
    pub likes: Option<String>,
    pub bookmarks: Option<String>,
    pub replies: Option<String>,
    pub reposts: Option<String>,
    pub quotes: Option<String>,
}
#[derive(Serialize)]
pub struct MediaCount {
    pub images: usize,
    pub videos: usize,
    pub unsupported: usize,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortPostSummary {
    pub id: String,
    pub source_url: String,
    pub author: XAuthor,
    pub published_ms: i64,
    pub published: Option<String>,
    pub favorite: bool,
    pub text: String,
    pub text_truncated: bool,
    pub has_quote: bool,
    pub quote_author: Option<XAuthor>,
    pub reposters: Vec<XAuthor>,
    pub media_count: MediaCount,
    pub metrics: XMetrics,
    pub collected_replies_count: i64,
}
#[derive(Serialize)]
pub struct ShortPostPage {
    pub total: usize,
    pub limit: u32,
    pub offset: u32,
    pub items: Vec<ShortPostSummary>,
}
#[derive(Serialize)]
pub struct XMedia {
    pub position: usize,
    pub kind: &'static str,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration: Option<f64>,
}
#[derive(Serialize)]
pub struct ShortPostMedia {
    #[serde(flatten)]
    pub media: XMedia,
    pub available: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotedPost {
    pub id: String,
    pub source_url: String,
    pub author: XAuthor,
    pub published_ms: i64,
    pub published: Option<String>,
    pub text: String,
    pub media: Vec<XMedia>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct XReplyTarget {
    pub handle: Option<String>,
    pub post_id: Option<String>,
    pub url: Option<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyScan {
    pub scan_status: String,
    pub finished: bool,
    pub last_attempt_ms: Option<i64>,
    pub platform_reply_count: Option<String>,
}
impl ReplyScan {
    pub fn from_observation(
        failed: Option<bool>,
        finished: bool,
        last_attempt_ms: Option<i64>,
        platform_count: Option<i64>,
    ) -> Self {
        Self {
            scan_status: match failed {
                None => "not_collected",
                Some(true) => "failed",
                Some(false) => "ok",
            }
            .into(),
            finished,
            last_attempt_ms,
            platform_reply_count: platform_count.map(|n| n.to_string()),
        }
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortPostReplies {
    pub collected_count: i64,
    #[serde(flatten)]
    pub scan: ReplyScan,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortPostDetail {
    pub id: String,
    pub source_url: String,
    pub author: XAuthor,
    pub published_ms: i64,
    pub published: Option<String>,
    pub favorite: bool,
    pub reposters: Vec<XAuthor>,
    pub replying_to: Option<XReplyTarget>,
    pub text: String,
    pub quotes: Vec<QuotedPost>,
    pub media: Vec<ShortPostMedia>,
    pub metrics: XMetrics,
    pub metrics_observed_ms: Option<i64>,
    pub replies: ShortPostReplies,
}
pub struct ShortPostImage {
    pub short_post_id: String,
    pub position: i64,
    pub mime_type: &'static str,
    pub bytes: Vec<u8>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    pub id: String,
    pub parent_id: String,
    pub replying_to: Option<String>,
    pub is_root_author: bool,
    pub author: XAuthor,
    pub text: String,
    pub published_ms: i64,
    pub published: Option<String>,
    pub metrics: XMetrics,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommentPage {
    pub root_id: String,
    pub root_type: String,
    pub root_author_handle: String,
    #[serde(flatten)]
    pub scan: ReplyScan,
    pub total: usize,
    pub limit: u32,
    pub offset: u32,
    pub items: Vec<Comment>,
}
