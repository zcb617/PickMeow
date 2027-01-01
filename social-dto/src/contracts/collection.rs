use super::{AuthorProgressDto, AuthorReportDto, JsInteger};
use crate::models::{
    batch::TaskStatus,
    collection,
    schedule::{BilibiliPlan, CollectionKind, Plan, PostPlan, YoutubePlan},
};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct SaveCollectionPlan {
    enabled: bool,
    times: Vec<String>,
    #[serde(default = "default_scope")]
    scope: Vec<CollectionKind>,
    #[serde(default)]
    post: PostPlan,
    youtube: Option<YoutubePlan>,
    bilibili: Option<BilibiliPlan>,
    #[serde(rename = "bilibiliCookieAction")]
    pub bilibili_cookie_action: Option<CookieAction>,
    #[serde(rename = "cookieAction")]
    pub cookie_action: Option<CookieAction>,
}

#[derive(Clone, Copy, Deserialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum CookieAction {
    Replace,
    Clear,
}

fn default_scope() -> Vec<CollectionKind> {
    Plan::default().scope
}

impl SaveCollectionPlan {
    pub fn includes_bilibili(&self) -> bool {
        self.bilibili.is_some()
    }
    pub fn into_plan(self) -> (Plan, bool) {
        let supplied_youtube = self.youtube.is_some();
        (
            Plan {
                enabled: self.enabled,
                times: self.times,
                scope: self.scope,
                post: self.post,
                youtube: self.youtube.unwrap_or_default(),
                bilibili: self.bilibili.unwrap_or_default(),
            },
            supplied_youtube,
        )
    }
}

#[derive(Deserialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum CollectionPlatform {
    X,
}

#[derive(Deserialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(untagged)]
pub enum CollectAuthors {
    One(String),
    Specified(Vec<String>),
}

#[derive(Deserialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(tag = "mode", rename_all = "lowercase", deny_unknown_fields)]
pub enum CollectRequest {
    Authors {
        platform: CollectionPlatform,
        content: Vec<CollectionKind>,
        #[serde(rename = "articleMinutes")]
        article_minutes: Option<u32>,
        #[serde(rename = "postMinutes")]
        post_minutes: Option<u32>,
        author: Option<CollectAuthors>,
    },
    Link {
        url: String,
    },
    #[serde(rename = "youtubeChannels")]
    YoutubeChannels {
        #[serde(rename = "accountIds")]
        account_ids: Option<Vec<JsInteger>>,
        days: u32,
    },
    #[serde(rename = "bilibiliChannels")]
    BilibiliChannels {
        #[serde(rename = "accountIds")]
        account_ids: Option<Vec<JsInteger>>,
        #[serde(default = "default_bilibili_days")]
        days: u32,
    },
    #[serde(rename = "bilibiliRetry")]
    BilibiliRetry {
        #[serde(rename = "taskId")]
        task_id: JsInteger,
    },
    #[serde(rename = "bilibiliPart")]
    BilibiliPart {
        bvid: String,
        part: u32,
    },
    #[serde(rename = "youtubeRetry")]
    YoutubeRetry {
        #[serde(rename = "taskId")]
        task_id: JsInteger,
    },
}

fn default_bilibili_days() -> u32 {
    1
}

impl From<CollectRequest> for collection::Request {
    fn from(request: CollectRequest) -> Self {
        match request {
            CollectRequest::Authors {
                platform: CollectionPlatform::X,
                content,
                article_minutes,
                post_minutes,
                author,
            } => Self::Authors {
                content,
                article_minutes,
                post_minutes,
                authors: author.map(|selected| match selected {
                    CollectAuthors::One(handle) => vec![handle],
                    CollectAuthors::Specified(handles) => handles,
                }),
            },
            CollectRequest::Link { url } => Self::Link(url),
            CollectRequest::BilibiliChannels { account_ids, days } => Self::BilibiliChannels {
                account_ids: account_ids.map(|ids| ids.into_iter().map(JsInteger::get).collect()),
                days,
            },
            CollectRequest::BilibiliRetry { task_id } => Self::BilibiliRetry {
                task_id: task_id.get(),
            },
            CollectRequest::BilibiliPart { bvid, part } => Self::BilibiliPart { bvid, part },
            CollectRequest::YoutubeChannels { account_ids, days } => Self::YoutubeChannels {
                account_ids: account_ids.map(|ids| ids.into_iter().map(JsInteger::get).collect()),
                days,
            },
            CollectRequest::YoutubeRetry { task_id } => Self::YoutubeRetry {
                task_id: task_id.get(),
            },
        }
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum CollectionProgress {
    Author { progress: AuthorProgressDto },
    BrowserWaiting { waiting: bool },
    AuthorFinished { ended: JsInteger },
}

impl TryFrom<collection::Progress> for CollectionProgress {
    type Error = &'static str;

    fn try_from(value: collection::Progress) -> Result<Self, Self::Error> {
        Ok(match value {
            collection::Progress::Author(progress) => Self::Author {
                progress: progress.try_into()?,
            },
            collection::Progress::BrowserWaiting { waiting } => Self::BrowserWaiting { waiting },
            collection::Progress::AuthorFinished { ended_ms } => Self::AuthorFinished {
                ended: ended_ms.try_into()?,
            },
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(tag = "mode", rename_all = "lowercase")]
pub enum CollectResult {
    Authors {
        articles: Option<ArticleCollection>,
        posts: Option<PostCollection>,
    },
    Link {
        content: CollectionKind,
        id: String,
        existing: bool,
        warnings: Vec<String>,
    },
    Bilibili {
        #[serde(rename = "taskId")]
        task_id: JsInteger,
        status: TaskStatus,
        #[serde(rename = "videoId")]
        video_id: Option<String>,
        existing: Option<bool>,
    },
    Youtube {
        #[serde(rename = "taskId")]
        task_id: JsInteger,
        status: TaskStatus,
        #[serde(rename = "videoId")]
        video_id: Option<String>,
        existing: Option<bool>,
    },
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ArticleCollection {
    Batch,
    Author {
        report: Box<AuthorReportDto>,
        ended: JsInteger,
    },
    Failed {
        message: String,
    },
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum PostCollection {
    Task { status: TaskStatus },
    Failed { message: String },
}

impl TryFrom<collection::ManualResult> for CollectResult {
    type Error = &'static str;

    fn try_from(value: collection::ManualResult) -> Result<Self, Self::Error> {
        Ok(match value {
            collection::ManualResult::Authors { articles, posts } => Self::Authors {
                articles: match articles {
                    None => None,
                    Some(Ok(None)) => Some(ArticleCollection::Batch),
                    Some(Ok(Some(completion))) => Some(ArticleCollection::Author {
                        report: Box::new(completion.report.try_into()?),
                        ended: completion.ended_ms.try_into()?,
                    }),
                    Some(Err(error)) => Some(ArticleCollection::Failed {
                        message: error.to_string(),
                    }),
                },
                posts: posts.map(|result| match result {
                    Ok(status) => PostCollection::Task { status },
                    Err(error) => PostCollection::Failed {
                        message: error.to_string(),
                    },
                }),
            },
            collection::ManualResult::Link {
                content,
                id,
                existing,
                warnings,
            } => Self::Link {
                content,
                id,
                existing,
                warnings,
            },
            collection::ManualResult::Bilibili {
                task_id,
                status,
                video_id,
                existing,
            } => Self::Bilibili {
                task_id: task_id.try_into()?,
                status,
                video_id,
                existing,
            },
            collection::ManualResult::Youtube {
                task_id,
                status,
                video_id,
                existing,
            } => Self::Youtube {
                task_id: task_id.try_into()?,
                status,
                video_id,
                existing,
            },
        })
    }
}

#[cfg(test)]
mod tests;
