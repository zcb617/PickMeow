use super::{AuthorProgressDto, AuthorReportDto, JsInteger};
use crate::models::{batch::TaskStatus, collection, schedule::CollectionKind};
use serde::{Deserialize, Serialize};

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
        }
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum CollectionProgress {
    Author { progress: AuthorProgressDto },
    AuthorFinished { ended: JsInteger },
}

impl TryFrom<collection::Progress> for CollectionProgress {
    type Error = &'static str;

    fn try_from(value: collection::Progress) -> Result<Self, Self::Error> {
        Ok(match value {
            collection::Progress::Author(progress) => Self::Author {
                progress: progress.try_into()?,
            },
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
        })
    }
}
