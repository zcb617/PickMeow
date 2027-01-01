use super::batch::TaskStatus;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FetchScope {
    TimeRange { from_ms: i64, to_ms: i64 },
    Count(usize),
}

#[derive(Debug, Clone)]
pub struct FetchRequest {
    pub handle: String,
    pub scope: FetchScope,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplyList {
    pub success: Option<bool>,
    pub posts: Vec<ShortPost>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShortPost {
    pub id: String,
    pub url: String,
    pub text: String,
    pub published_ms: i64,
    pub author: PostAuthor,
    pub media: Vec<PostMedia>,
    pub metrics: PostMetrics,
    pub replying_to: Option<ReplyTarget>,
    pub quote: Option<Box<ShortPost>>,
    pub reposted_by: Option<PostAuthor>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostAuthor {
    pub handle: String,
    pub name: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PostMedia {
    pub kind: String,
    pub url: Option<String>,
    pub thumbnail_url: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostMetrics {
    pub views: Option<u64>,
    pub likes: Option<u64>,
    pub bookmarks: Option<u64>,
    pub replies: Option<u64>,
    pub reposts: Option<u64>,
    pub quotes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplyTarget {
    pub handle: Option<String>,
    pub post_id: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FetchResult {
    pub posts: Vec<ShortPost>,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum TaskTrigger {
    Scheduled,
    Manual,
}

/// Short-post task summary. All times are Unix milliseconds.
#[derive(Debug, Clone, PartialEq)]
pub struct Task {
    pub id: i64,
    pub from_ms: i64,
    pub to_ms: i64,
    pub started_ms: i64,
    pub ended_ms: Option<i64>,
    pub status: TaskStatus,
    pub trigger: TaskTrigger,
    pub post_id: Option<String>,
    pub current: Option<String>,
    pub completed: u32,
    pub total: u32,
    pub success: u32,
    pub failed: u32,
    /// Newly inserted distinct posts, including those saved on partial fetches.
    pub added: u32,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuthorRecord {
    pub has_screenshot: bool,
    pub handle: String,
    pub from_ms: i64,
    pub to_ms: i64,
    /// A scheduled window that ends before the author's existing checkpoint.
    pub covered_through_ms: Option<i64>,
    /// None means the author was never started.
    pub status: Option<TaskStatus>,
    pub added: u32,
    pub error: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct ArchivedShortPost {
    pub post: ShortPost,
    pub reposters: Vec<PostAuthor>,
    pub favorite: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PostMediaKind {
    Image,
    Video,
    Unsupported,
}

pub struct PostMediaSource {
    pub url: String,
    pub format: PostMediaFormat,
    pub max_bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostMediaFormat {
    Image,
    Mp4,
    Webm,
}

impl PostMediaFormat {
    pub fn extension(self, bytes: &[u8]) -> Option<&'static str> {
        match self {
            Self::Image if bytes.starts_with(b"\xff\xd8\xff") => Some("jpg"),
            Self::Image if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => Some("png"),
            Self::Image if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") => {
                Some("gif")
            }
            Self::Image if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") => {
                Some("webp")
            }
            Self::Mp4 if bytes.get(4..8) == Some(b"ftyp") => Some("mp4"),
            Self::Webm if bytes.starts_with(b"\x1a\x45\xdf\xa3") => Some("webm"),
            _ => None,
        }
    }
}

impl PostMedia {
    pub fn kind(&self) -> PostMediaKind {
        match self.kind.as_str() {
            "photo" | "image" => PostMediaKind::Image,
            "video" | "gif" | "animated_gif" => PostMediaKind::Video,
            _ => PostMediaKind::Unsupported,
        }
    }
}
