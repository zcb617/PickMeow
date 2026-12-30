//! YouTube business entry points. Commands and the scheduler share the same persisted task flow.
mod date;
mod execute;
mod library;
mod tasks;
#[cfg(test)]
mod tests;

pub use library::{
    channels, cover, detail, favorite_count, followed_channel_id, list, list_cards, metric_history,
    open_channel, open_source, set_favorite, sync_metrics,
};

pub fn shutdown_ytd_invocations() -> bool {
    crate::platforms::youtube::shutdown_ytd_invocations()
}

pub use tasks::{
    control::{control, state as run_state},
    details, history, recover, Prepared,
};
pub(super) use tasks::{prepare_scheduled, try_lease, Job};

use crate::{
    models::{collection::ManualResult, ImportResult},
    repositories::youtube::Youtube,
};
use std::path::Path;

pub(super) async fn run(data: &Path, job: Job, changed: impl Fn()) -> ImportResult<ManualResult> {
    tasks::run(data, job, changed).await
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn collection_plan(data: &Path) -> ImportResult<crate::models::schedule::YoutubePlan> {
    Ok(crate::services::browser::configuration(data)?
        .1
        .plan
        .youtube)
}
