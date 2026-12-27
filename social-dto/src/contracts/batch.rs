//! Public task data. Never export storage-only fields from Round or AuthorReport.
use super::{AuthorReportDto, JsInteger};
use crate::models::{
    batch::{
        Attempt, Event, History, Operation, Outcome, RunState, TaskRecord, TaskStatus, Trigger,
    },
    browser::Browser,
    metrics::Review,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod events;
pub use events::BatchEvent;

// A new storage value must not fall through to a successful task in the UI.
#[derive(Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
enum OperationKind {
    Article,
    Author,
    Media,
    Metrics,
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
enum OperationOutcome {
    Success,
    Partial,
    Failed,
    Skipped,
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct BatchOperation {
    started: JsInteger,
    kind: OperationKind,
    target: String,
    article: Option<String>,
    outcome: OperationOutcome,
    summary: String,
    message: Option<String>,
}

impl TryFrom<Operation> for BatchOperation {
    type Error = &'static str;

    fn try_from(op: Operation) -> Result<Self, Self::Error> {
        Ok(Self {
            started: op.started.try_into()?,
            kind: serde_json::from_value(op.kind.into()).map_err(|_| "未知的手动任务类型")?,
            target: op.target,
            article: op.article,
            outcome: serde_json::from_value(op.outcome.into()).map_err(|_| "未知的手动任务结果")?,
            summary: op.summary,
            message: op.message,
        })
    }
}

#[test]
fn ipc_operation_rejects_unrecognized_labels() {
    let op = |kind: &str, outcome: &str| {
        BatchOperation::try_from(Operation {
            started: 42,
            kind: kind.into(),
            outcome: outcome.into(),
            target: String::new(),
            article: None,
            summary: String::new(),
            message: None,
        })
    };
    assert!(op("metrics", "skipped").is_ok());
    assert!(op("article", "unexpected").is_err());
    assert!(op("unexpected", "success").is_err());
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct MetricFailure {
    id: String,
    title: String,
    at: JsInteger,
    message: String,
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct BatchReview {
    planned: JsInteger,
    success: JsInteger,
    skipped: JsInteger,
    failures: Vec<MetricFailure>,
}

impl TryFrom<Review> for BatchReview {
    type Error = &'static str;

    fn try_from(review: Review) -> Result<Self, Self::Error> {
        let mut failures = Vec::with_capacity(review.failures.len());
        for f in review.failures {
            failures.push(MetricFailure {
                id: f.id,
                title: f.title,
                at: f.at.try_into()?,
                message: f.message,
            });
        }
        Ok(Self {
            planned: review.planned.try_into()?,
            success: review.success.try_into()?,
            skipped: review.skipped.try_into()?,
            failures,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct BatchMediaStatus {
    remaining: JsInteger,
    articles: JsInteger,
    planned: Option<JsInteger>,
    saved: JsInteger,
    unverified: bool,
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct BatchAuthorCounts {
    success: JsInteger,
    failed: JsInteger,
    skipped: JsInteger,
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(rename_all = "camelCase")]
struct BatchRecord {
    id: JsInteger,
    state: RunState,
    trigger: Trigger,
    browser: Browser,
    started: JsInteger,
    ended: Option<JsInteger>,
    source: Option<JsInteger>,
    handles: Vec<String>,
    specified: bool,
    added: JsInteger,
    outcomes: BTreeMap<String, Outcome>,
    unresolved: Vec<String>,
    media: BatchMediaStatus,
    review: Option<BatchReview>,
    author_counts: BatchAuthorCounts,
    discovery_status: TaskStatus,
    overall_status: TaskStatus,
}

impl TryFrom<TaskRecord> for BatchRecord {
    type Error = &'static str;

    fn try_from(task: TaskRecord) -> Result<Self, Self::Error> {
        let r = task.record;
        Ok(Self {
            id: r.id.try_into()?,
            state: r.state,
            trigger: r.round.trigger,
            browser: r.round.browser,
            started: r.round.started.try_into()?,
            ended: r.ended.map(JsInteger::try_from).transpose()?,
            source: r.round.source.map(JsInteger::try_from).transpose()?,
            handles: r.round.handles,
            specified: r.round.specified,
            added: r.round.added.try_into()?,
            outcomes: r.round.outcomes,
            unresolved: r.unresolved,
            media: BatchMediaStatus {
                remaining: r.media.remaining.try_into()?,
                articles: r.media.articles.try_into()?,
                planned: r.media.planned.map(JsInteger::try_from).transpose()?,
                saved: r.media.saved.try_into()?,
                unverified: r.media.unverified,
            },
            review: r.review.map(BatchReview::try_from).transpose()?,
            author_counts: BatchAuthorCounts {
                success: task.counts.success.try_into()?,
                failed: task.counts.failed.try_into()?,
                skipped: task.counts.skipped.try_into()?,
            },
            discovery_status: task.discovery,
            overall_status: task.overall,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct BatchPriorError {
    handle: String,
    at: JsInteger,
    message: String,
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct BatchHistory {
    records: Vec<BatchRecord>,
    prior: Vec<BatchPriorError>,
    operations: Vec<BatchOperation>,
    pending: Vec<String>,
}

impl TryFrom<History<TaskRecord>> for BatchHistory {
    type Error = &'static str;

    fn try_from(history: History<TaskRecord>) -> Result<Self, Self::Error> {
        let mut prior = Vec::with_capacity(history.prior.len());
        for p in history.prior {
            prior.push(BatchPriorError {
                handle: p.handle,
                at: p.at.try_into()?,
                message: p.message,
            });
        }
        Ok(Self {
            records: history
                .records
                .into_iter()
                .map(BatchRecord::try_from)
                .collect::<Result<_, _>>()?,
            operations: history
                .operations
                .into_iter()
                .map(BatchOperation::try_from)
                .collect::<Result<_, _>>()?,
            pending: history.pending,
            prior,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct BatchAttempt {
    sequence: JsInteger,
    at: JsInteger,
    handle: String,
    retry: bool,
    outcome: Outcome,
    message: Option<String>,
    report: Option<AuthorReportDto>,
    images: JsInteger,
    #[serde(default)]
    pub image_labels: Vec<String>,
}

#[test]
fn ipc_attempt_legacy_defaults_and_post_detail_wire_names() {
    use serde_json::{from_value, json, to_value};
    let mut raw = json!({"sequence":1,"at":123,"handle":"alice","retry":false,"outcome":"failed","images":1,
        "report":{"from":1,"to":100,"found":3,"added":1,"existing":0,"partial":1,"incomplete":"未完成"}});
    let project = |raw| {
        to_value(BatchAttempt::try_from(from_value::<Attempt>(raw).unwrap()).unwrap()).unwrap()
    };
    let legacy = project(raw.clone());
    assert_eq!(legacy["image_labels"], json!([]));
    assert_eq!(legacy["report"]["items"], json!([]));
    assert_eq!(legacy["report"]["failed"], 0);
    assert_eq!(legacy["report"]["skipped"], 0);
    assert_eq!(legacy["report"]["incomplete"], "未完成");
    raw["image_labels"] = json!(["失败现场"]);
    raw["report"]["skipped"] = json!(1);
    raw["report"]["failed"] = json!(1);
    raw["report"]["items"] = json!([
        {"kind":"paywall","id":"1","url":"https://x.com/alice/status/1","title":null,"reason":"付费"},
        {"kind":"failed","id":"2","url":"https://x.com/alice/status/2","title":null,"reason":"超时"},
        {"kind":"missing_media","id":"3","url":"https://x.com/alice/status/3","title":"标题","reason":"缺图"}]);
    let result = project(raw.clone());
    assert_eq!(result["image_labels"], raw["image_labels"]);
    assert_eq!(result["report"]["items"], raw["report"]["items"]);
    assert_eq!(result["report"]["failed"], 1);
    assert_eq!(result["report"]["skipped"], 1);
}

impl TryFrom<Attempt> for BatchAttempt {
    type Error = &'static str;

    fn try_from(a: Attempt) -> Result<Self, Self::Error> {
        Ok(Self {
            sequence: a.sequence.try_into()?,
            at: a.at.try_into()?,
            handle: a.handle,
            retry: a.retry,
            outcome: a.outcome,
            message: a.message,
            report: a.report.map(AuthorReportDto::try_from).transpose()?,
            images: a.images.try_into()?,
            image_labels: a.image_labels,
        })
    }
}
