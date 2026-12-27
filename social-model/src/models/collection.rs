use super::{
    archive::{AuthorProgress, AuthorReport},
    batch::TaskStatus,
    schedule::CollectionKind,
    ImportResult,
};

pub enum Request {
    Authors {
        content: Vec<CollectionKind>,
        article_minutes: Option<u32>,
        post_minutes: Option<u32>,
        // None is the entire enabled roster; Some is always a specified list.
        authors: Option<Vec<String>>,
    },
    Link(String),
}

pub enum Progress {
    Author(AuthorProgress),
    AuthorFinished { ended_ms: i64 },
}

pub struct AuthorCompletion {
    pub report: AuthorReport,
    pub ended_ms: i64,
}

pub enum ManualResult {
    Authors {
        articles: Option<ImportResult<Option<Box<AuthorCompletion>>>>,
        posts: Option<ImportResult<TaskStatus>>,
    },
    Link {
        content: CollectionKind,
        id: String,
        existing: bool,
        warnings: Vec<String>,
    },
}
