use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Video {
    pub id: String,
    pub channel_id: String,
    pub channel_handle_key: Option<String>,
    pub channel_name: String,
    pub title: String,
    pub url: String,
    /// Calendar date (`YYYY-MM-DD`), without a publication time or time zone.
    pub published_date: String,
    pub duration_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcript {
    pub text: String,
    pub language: Option<String>,
    pub segments: Vec<TranscriptSegment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptSegment {
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub text: String,
    pub append: bool,
    pub offsets: Vec<TranscriptWordOffset>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptWordOffset {
    pub offset_ms: i64,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Metrics {
    pub views: Option<i64>,
    pub likes: Option<i64>,
    pub comments: Option<i64>,
}

impl Metrics {
    pub fn is_empty(&self) -> bool {
        self.views.is_none() && self.likes.is_none() && self.comments.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricSnapshot {
    pub observed_ms: i64,
    pub planned_ms: Option<i64>,
    pub observed_date: Option<NaiveDate>,
    pub values: Metrics,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricValue {
    pub count: i64,
    pub observed_ms: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LatestMetrics {
    pub views: Option<MetricValue>,
    pub likes: Option<MetricValue>,
    pub comments: Option<MetricValue>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricHistory {
    pub latest: LatestMetrics,
    pub snapshots: Vec<MetricSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricCandidate {
    pub video: Video,
    pub last_planned_ms: Option<i64>,
    pub last_automatic_date: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoSummary {
    pub video: Video,
    pub channel_spans: Vec<(usize, usize)>,
    pub title_spans: Vec<(usize, usize)>,
    pub favorite: bool,
    pub has_cover: bool,
    pub metrics: LatestMetrics,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoDetail {
    pub summary: VideoSummary,
    pub transcript: Transcript,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    #[default]
    Published,
    Views,
    Likes,
    Comments,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListQuery {
    pub keyword: Option<String>,
    pub channel_id: Option<String>,
    pub from_date: Option<String>,
    pub to_date: Option<String>,
    pub favorites_only: bool,
    pub sort: Sort,
    pub limit: Option<u32>,
    pub offset: u32,
}

impl Default for ListQuery {
    fn default() -> Self {
        Self {
            keyword: None,
            channel_id: None,
            from_date: None,
            to_date: None,
            favorites_only: false,
            sort: Sort::Published,
            limit: None,
            offset: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Channel {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Window {
    pub from_date: NaiveDate,
    pub to_date: NaiveDate,
}

impl Window {
    pub fn contains(self, date: NaiveDate) -> bool {
        (self.from_date..=self.to_date).contains(&date)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum TaskKind {
    Channels,
    Link,
    Metrics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename = "YoutubeTaskTrigger", rename_all = "lowercase")]
pub enum TaskTrigger {
    Manual,
    Scheduled,
    Retry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename = "YoutubeTaskStatus", rename_all = "lowercase")]
pub enum TaskStatus {
    Running,
    Success,
    Partial,
    Failed,
    Interrupted,
    Skipped,
}

pub const USER_STOP_REASON: &str = "用户已终止本轮采集";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename = "YoutubeRunPhase", rename_all = "lowercase")]
pub enum RunPhase {
    Running,
    Cooldown,
    Pausing,
    Paused,
    Stopping,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(
    rename = "YoutubeVideoProgress",
    tag = "phase",
    rename_all = "camelCase"
)]
pub enum VideoProgress {
    Scan { found: u32 },
    Process { done: u32, total: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename = "YoutubeRestriction", rename_all = "camelCase")]
pub enum Restriction {
    Http429,
    RateLimit,
    HumanVerification,
    LoginRequired,
    Unknown,
}

impl std::fmt::Display for Restriction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Http429 => "YouTube 请求过于频繁（HTTP 429）",
            Self::RateLimit => "YouTube 请求频率受限",
            Self::HumanVerification => "YouTube 要求人机验证",
            Self::LoginRequired => "YouTube 要求登录",
            Self::Unknown => "YouTube 访问受限，具体原因未知",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename = "YoutubeRunState")]
pub struct RunState {
    pub phase: RunPhase,
    pub restricted: bool,
    pub restriction: Option<Restriction>,
    pub videos: Option<VideoProgress>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTask {
    pub kind: TaskKind,
    pub trigger: TaskTrigger,
    pub source_task_id: Option<i64>,
    pub planned_ms: Option<i64>,
    pub started_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: i64,
    pub kind: TaskKind,
    pub trigger: TaskTrigger,
    pub source_task_id: Option<i64>,
    pub planned_ms: Option<i64>,
    pub started_ms: i64,
    pub ended_ms: Option<i64>,
    pub status: TaskStatus,
    pub added: u32,
    pub error: Option<String>,
    pub unresolved: u32,
    pub resolved: bool,
}

impl Task {
    pub fn was_stopped(&self) -> bool {
        self.status == TaskStatus::Interrupted && self.error.as_deref() == Some(USER_STOP_REASON)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum AttemptStage {
    Channel,
    Transcript,
    Metrics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum AttemptStatus {
    Skipped,
    Pending,
    Running,
    Success,
    Partial,
    Failed,
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptTarget {
    pub stage: AttemptStage,
    pub account_id: Option<i64>,
    pub channel_id: Option<String>,
    pub video_id: Option<String>,
    pub name: String,
    pub window: Option<Window>,
    pub automatic_retry: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoFailure {
    pub video_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptResult {
    pub status: AttemptStatus,
    pub added: u32,
    /// A scan covered the entire window, even if a discovered video's transcript failed.
    pub complete_scan: bool,
    pub failures: Vec<VideoFailure>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestrictionEvent {
    pub at_ms: i64,
    pub reason: Restriction,
    pub paused: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
    pub restrictions: Vec<RestrictionEvent>,
    pub sequence: i64,
    pub target: AttemptTarget,
    pub result: AttemptResult,
    pub resolved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskDetails {
    pub task: Task,
    pub attempts: Vec<Attempt>,
}
