use crate::{
    models::{
        batch::{
            Attempt, AuthorCounts, History, Outcome, Record, RunState, TaskRecord, TaskStatus,
        },
        ImportResult,
    },
    repositories::archive::{history as store, screenshots},
};
#[cfg(test)]
mod tests;

use std::{
    collections::{BTreeSet, HashMap},
    path::Path,
};

pub(super) mod manual;

pub fn recover(data: &Path) -> ImportResult<()> {
    if let Some(_lease) = store::lease(data)? {
        store::interrupt_open(data)?;
        // V4 did not store article IDs. Never guess from the author alone.
        for (id, from, attempt) in store::media::legacy(data)? {
            let Some(report) = attempt.report else {
                continue;
            };
            let Ok(mut articles) =
                store::media::candidates(data, &attempt.handle, from, attempt.at)
            else {
                continue;
            };
            if articles.len() != report.added
                || articles.first().map(|a| &a.0) != report.first.as_ref()
            {
                continue;
            }
            articles.retain(|(_, count)| *count > 0);
            if articles.len() <= report.partial {
                store::media::index_legacy(data, id, attempt.sequence, &articles)?;
            }
        }
    }
    Ok(())
}

// A later successful sync (including a single-author job) closes the issue,
// without changing the outcome of any previous attempt.
pub fn list(data: &Path) -> ImportResult<History> {
    let mut records = store::records(data)?;
    let mut prior = vec![];
    let mut pending = BTreeSet::new();
    let mut through = HashMap::new();
    for (handle, completed, legacy) in store::checkpoints(data)? {
        let key = handle.to_ascii_lowercase();
        if let Some(ms) = completed {
            through.insert(key.clone(), ms);
        }
        if let Some(error) = legacy.filter(|e| completed.is_none_or(|ms| ms < e.at)) {
            pending.insert(key);
            prior.push(error);
        }
    }
    for record in &mut records {
        if record.state == RunState::Running {
            continue;
        }
        for (handle, outcome) in &record.round.outcomes {
            if !matches!(
                outcome,
                Outcome::Failed | Outcome::Retry | Outcome::Interrupted
            ) {
                continue;
            }
            let key = handle.to_ascii_lowercase();
            if through
                .get(&key)
                .is_some_and(|ms| *ms >= record.round.started)
            {
                continue;
            }
            pending.insert(key);
            record.unresolved.push(handle.clone());
        }
    }
    Ok(History {
        records,
        operations: store::operations::list(data)?,
        prior,
        pending: pending.into_iter().collect(),
    })
}

/// New-article discovery and the whole scheduled run answer different questions.
/// A resolved retry must not rewrite either original result.
fn evaluate(record: Record) -> TaskRecord {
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

pub fn task_history(data: &Path) -> ImportResult<History<TaskRecord>> {
    let history = list(data)?;
    Ok(History {
        records: history.records.into_iter().map(evaluate).collect(),
        prior: history.prior,
        operations: history.operations,
        pending: history.pending,
    })
}

pub(super) fn retry_handles(data: &Path, source: Option<i64>) -> ImportResult<Vec<String>> {
    let history = list(data)?;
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

pub fn details(data: &Path, id: i64) -> ImportResult<Vec<Attempt>> {
    store::attempts(data, id)
}

pub(crate) fn save_post_screenshot(data: &Path, id: i64, handle: &str, image: &[u8]) {
    if screenshots::save(data, handle, Some(&format!("短文-{id}")), image).is_err() {
        eprintln!("[XBrowser] 短文采集异常时未能保存截图");
    }
}

pub(crate) fn mark_post_screenshots(
    data: &Path,
    id: i64,
    rows: &mut [crate::models::short_post::AuthorRecord],
) {
    let images = screenshots::short_post_images(data, id);
    for row in rows {
        row.has_screenshot = images.contains_key(&row.handle);
    }
}

pub fn post_screenshot(data: &Path, id: i64, handle: &str) -> ImportResult<Vec<u8>> {
    let images = screenshots::short_post_images(data, id);
    let name = images
        .get(handle)
        .ok_or("截图已过期或不可用（仅保留最近 50 张）")?;
    screenshots::read(data, name)
}

pub fn screenshot(data: &Path, id: i64, sequence: usize, index: usize) -> ImportResult<Vec<u8>> {
    store::screenshot(data, id, sequence, index)
}
