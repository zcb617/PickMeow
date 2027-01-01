//! X short-post task history and library projections.
use super::JsInteger;
use crate::models::{
    batch::TaskStatus,
    short_post::{
        ArchivedShortPost, AuthorRecord, PostAuthor, PostMediaKind, PostMetrics, ShortPost, Task,
        TaskTrigger,
    },
};
use serde::Serialize;

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ReplyListDto {
    success: Option<bool>,
    posts: Vec<ReplyDto>,
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(rename_all = "camelCase")]
struct ReplyDto {
    id: String,
    name: String,
    handle: String,
    text: String,
    published_ms: JsInteger,
    replying_to: Option<String>,
}
impl TryFrom<crate::models::short_post::ReplyList> for ReplyListDto {
    type Error = &'static str;
    fn try_from(list: crate::models::short_post::ReplyList) -> Result<Self, Self::Error> {
        let posts = list
            .posts
            .into_iter()
            .map(|p| {
                Ok(ReplyDto {
                    id: p.id,
                    name: p.author.name,
                    handle: p.author.handle,
                    text: p.text,
                    published_ms: p.published_ms.try_into()?,
                    replying_to: p.replying_to.and_then(|r| r.handle),
                })
            })
            .collect::<Result<_, Self::Error>>()?;
        Ok(Self {
            success: list.success,
            posts,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct PostTaskDto {
    id: JsInteger,
    started: JsInteger,
    ended: Option<JsInteger>,
    from: JsInteger,
    to: JsInteger,
    status: TaskStatus,
    trigger: TaskTrigger,
    post_id: Option<String>,
    current: Option<String>,
    completed: u32,
    total: u32,
    success: u32,
    failed: u32,
    added: u32,
    error: Option<String>,
}

impl TryFrom<Task> for PostTaskDto {
    type Error = &'static str;
    fn try_from(task: Task) -> Result<Self, Self::Error> {
        Ok(Self {
            id: task.id.try_into()?,
            started: task.started_ms.try_into()?,
            ended: task.ended_ms.map(JsInteger::try_from).transpose()?,
            from: task.from_ms.try_into()?,
            to: task.to_ms.try_into()?,
            status: task.status,
            trigger: task.trigger,
            post_id: task.post_id,
            current: task.current,
            completed: task.completed,
            total: task.total,
            success: task.success,
            failed: task.failed,
            added: task.added,
            error: task.error,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct PostAuthorRecordDto {
    has_screenshot: bool,
    handle: String,
    from: Option<JsInteger>,
    to: JsInteger,
    covered_through: Option<JsInteger>,
    status: Option<TaskStatus>,
    added: u32,
    error: Option<String>,
}

impl TryFrom<AuthorRecord> for PostAuthorRecordDto {
    type Error = &'static str;
    fn try_from(author: AuthorRecord) -> Result<Self, Self::Error> {
        Ok(Self {
            has_screenshot: author.has_screenshot,
            handle: author.handle,
            from: (author.from_ms <= author.to_ms)
                .then(|| author.from_ms.try_into())
                .transpose()?,
            to: author.to_ms.try_into()?,
            covered_through: author
                .covered_through_ms
                .map(JsInteger::try_from)
                .transpose()?,
            status: author.status,
            added: author.added,
            error: author.error,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ShortPostDto {
    id: String,
    published_ms: JsInteger,
    favorite: bool,
    content: ShortPostContent,
    quotes: Vec<ShortPostContent>,
    reposters: Vec<ShortPostAuthor>,
    metrics: ShortPostMetrics,
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct ShortPostContent {
    author: ShortPostAuthor,
    text: String,
    media: Vec<ShortPostMediaKind>,
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct ShortPostAuthor {
    handle: String,
    name: String,
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum ShortPostMediaKind {
    Image,
    Video,
    Unsupported,
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct ShortPostMetrics {
    views: Option<String>,
    likes: Option<String>,
    bookmarks: Option<String>,
    replies: Option<String>,
    reposts: Option<String>,
}

impl From<PostAuthor> for ShortPostAuthor {
    fn from(author: PostAuthor) -> Self {
        Self {
            handle: author.handle,
            name: author.name,
        }
    }
}

impl ShortPostContent {
    fn take(post: ShortPost) -> (Self, Option<Box<ShortPost>>) {
        let content = Self {
            author: post.author.into(),
            text: post.text,
            media: post
                .media
                .iter()
                .map(|item| match item.kind() {
                    PostMediaKind::Image => ShortPostMediaKind::Image,
                    PostMediaKind::Video => ShortPostMediaKind::Video,
                    PostMediaKind::Unsupported => ShortPostMediaKind::Unsupported,
                })
                .collect(),
        };
        (content, post.quote)
    }
}

impl From<PostMetrics> for ShortPostMetrics {
    fn from(metrics: PostMetrics) -> Self {
        let decimal = |value: Option<u64>| value.map(|n| n.to_string());
        Self {
            views: decimal(metrics.views),
            likes: decimal(metrics.likes),
            bookmarks: decimal(metrics.bookmarks),
            replies: decimal(metrics.replies),
            reposts: decimal(metrics.reposts),
        }
    }
}

impl TryFrom<ArchivedShortPost> for ShortPostDto {
    type Error = &'static str;

    fn try_from(archived: ArchivedShortPost) -> Result<Self, Self::Error> {
        let post = archived.post;
        let id = post.id.clone();
        let published_ms = post.published_ms.try_into()?;
        let metrics = post.metrics.clone().into();
        let (content, mut quoted) = ShortPostContent::take(post);
        let mut quotes = Vec::new();
        while let Some(quote) = quoted {
            let (content, next) = ShortPostContent::take(*quote);
            quotes.push(content);
            quoted = next;
        }
        Ok(Self {
            id,
            published_ms,
            favorite: archived.favorite,
            content,
            quotes,
            reposters: archived.reposters.into_iter().map(Into::into).collect(),
            metrics,
        })
    }
}
