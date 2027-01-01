use super::{
    archive::{AuthorProgress, AuthorReport},
    browser::Browser,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Default, PartialEq, Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum Control {
    #[default]
    Continue,
    Pause,
    Stop,
}

#[derive(Serialize, Deserialize, PartialEq, Debug, Copy, Clone)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Complete,
    Skipped,
    Retry,
    Failed,
    Interrupted,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum Trigger {
    Manual,
    Retry,
    Scheduled,
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Event {
    Start {
        trigger: Trigger,
        specified: bool,
        handles: Vec<String>,
        to: i64,
        browser: Browser,
    },
    Working {
        handle: String,
        retry: bool,
        progress: Option<AuthorProgress>,
    },
    Attempt {
        handle: String,
        retry: bool,
        outcome: Outcome,
        message: Option<String>,
        report: Option<Box<AuthorReport>>,
    },
    Review {
        progress: super::metrics::Review,
    },
    Paused {
        reason: String,
    },
    BrowserWaiting {
        waiting: bool,
    },
    PostsBrowserWaiting {
        waiting: bool,
    },
    Finished {
        summary: Summary,
    },
    Aborted {
        message: String,
    },
    ScheduleError {
        message: String,
    },
    PostsChanged {
        error: Option<String>,
    },
    BilibiliChanged {
        error: Option<String>,
    },
    YoutubeChanged {
        error: Option<String>,
    },
}

#[derive(Clone, Serialize)]
pub struct Summary {
    pub stopped: bool,
    pub failed: usize,
}

#[derive(Serialize, Deserialize)]
pub struct Round {
    pub trigger: Trigger,
    pub browser: Browser,
    pub started: i64,
    pub handles: Vec<String>,
    #[serde(default)]
    pub specified: bool,
    pub source: Option<i64>,
    pub added: usize,
    pub outcomes: std::collections::BTreeMap<String, Outcome>,
}

#[derive(Serialize)]
pub struct Record {
    pub id: i64,
    #[serde(flatten)]
    pub round: Round,
    pub state: RunState,
    pub ended: Option<i64>,
    pub unresolved: Vec<String>,
    pub media: MediaStatus,
    pub review: Option<super::metrics::Review>,
}

#[derive(Serialize)]
pub struct MediaStatus {
    pub remaining: i64,
    pub articles: i64,
    pub planned: Option<i64>,
    pub saved: i64,
    pub unverified: bool,
}

#[derive(Serialize)]
pub struct MediaProgress {
    pub planned: usize,
    pub saved: usize,
    pub index: usize,
    pub articles: usize,
    pub title: String,
    pub progress: super::archive::RepairProgress,
}

#[derive(Serialize)]
pub struct MediaResult {
    pub planned: usize,
    pub saved: usize,
    pub issues: Vec<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Attempt {
    pub sequence: usize,
    pub at: i64,
    pub handle: String,
    pub retry: bool,
    pub outcome: Outcome,
    pub message: Option<String>,
    pub report: Option<AuthorReport>,
    pub images: usize,
    #[serde(default)]
    pub image_labels: Vec<String>,
}

#[derive(Serialize)]
pub struct PriorError {
    pub handle: String,
    pub at: i64,
    pub message: String,
}

#[derive(Serialize)]
pub struct Operation {
    pub started: i64,
    pub kind: String,
    pub target: String,
    pub article: Option<String>,
    pub outcome: String,
    pub summary: String,
    pub message: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum RunState {
    Running,
    Finished,
    Interrupted,
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum TaskStatus {
    Running,
    Interrupted,
    Stopped,
    Success,
    Partial,
    Failed,
    Skipped,
}

#[derive(Default, Debug, PartialEq)]
pub struct AuthorCounts {
    pub success: usize,
    pub failed: usize,
    pub skipped: usize,
}

pub struct TaskRecord {
    pub record: Record,
    pub counts: AuthorCounts,
    pub discovery: TaskStatus,
    pub overall: TaskStatus,
}

pub struct History<R = Record> {
    pub records: Vec<R>,
    pub prior: Vec<PriorError>,
    pub operations: Vec<Operation>,
    pub pending: Vec<String>,
}
