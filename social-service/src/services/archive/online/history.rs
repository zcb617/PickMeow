use crate::{
    models::{
        batch::{AuthorCounts, Outcome, Record, RunState, TaskRecord, TaskStatus},
        ImportResult,
    },
    repositories::archive::history as store,
};
#[cfg(test)]
mod tests;

use super::super::{article_service, ArticleService};
use std::path::Path;

pub(in super::super) mod manual;

/// New-article discovery and the whole scheduled run answer different questions.
/// A resolved retry must not rewrite either original result.
pub(in super::super) fn evaluate(record: Record) -> TaskRecord {
    let mut counts = AuthorCounts::default();
    for outcome in record.round.outcomes.values() {
        match outcome {
            Outcome::Complete => counts.success += 1,
            Outcome::Failed => counts.failed += 1,
            Outcome::Skipped => counts.skipped += 1,
            Outcome::Retry | Outcome::Interrupted => (),
        }
    }
    let discovery = match record.state {
        RunState::Running => TaskStatus::Running,
        RunState::Interrupted => TaskStatus::Interrupted,
        RunState::Stopped => TaskStatus::Stopped,
        RunState::Finished if counts.failed > 0 => {
            if counts.failed == record.round.handles.len() {
                TaskStatus::Failed
            } else {
                TaskStatus::Partial
            }
        }
        RunState::Finished if counts.skipped > 0 => TaskStatus::Skipped,
        RunState::Finished => TaskStatus::Success,
    };
    let overall = match (record.state, &record.review) {
        (RunState::Finished, Some(review)) if counts.failed > 0 || !review.failures.is_empty() => {
            if counts.success > 0 || review.success > 0 {
                TaskStatus::Partial
            } else {
                TaskStatus::Failed
            }
        }
        (RunState::Finished, Some(review)) if review.skipped > 0 => TaskStatus::Skipped,
        _ => discovery,
    };
    TaskRecord {
        record,
        counts,
        discovery,
        overall,
    }
}

pub(super) fn retry_handles(data: &Path, source: Option<i64>) -> ImportResult<Vec<String>> {
    let history = article_service().history_list(data)?;
    match source {
        None => Ok(history.pending),
        Some(id) => Ok(history
            .records
            .into_iter()
            .find(|r| r.id == id)
            .ok_or("找不到原采集任务")?
            .unresolved
            .into_iter()
            .map(|h| h.to_ascii_lowercase())
            .collect()),
    }
}
