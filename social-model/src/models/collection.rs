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
    YoutubeChannels {
        account_ids: Option<Vec<i64>>,
        days: u32,
    },
    YoutubeRetry {
        task_id: i64,
    },
    BilibiliChannels {
        account_ids: Option<Vec<i64>>,
        days: u32,
    },
    BilibiliRetry {
        task_id: i64,
    },
    BilibiliPart {
        bvid: String,
        part: u32,
    },
}

pub enum Progress {
    Author(AuthorProgress),
    BrowserWaiting { waiting: bool },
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
    Bilibili {
        task_id: i64,
        status: TaskStatus,
        video_id: Option<String>,
        existing: Option<bool>,
    },
    Youtube {
        task_id: i64,
        status: TaskStatus,
        video_id: Option<String>,
        existing: Option<bool>,
    },
}
