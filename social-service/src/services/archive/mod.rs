mod article_service;
mod article_service_impl;
pub use article_service::ArticleService;
mod external;
#[cfg(feature = "test-support")]
pub use crate::repositories::archive::external::seed_api_fixture;
pub use external::ExternalVideoStream;
mod online;
mod video;
pub mod video_playback;
use crate::{models::ImportResult, platforms::x};
#[cfg(test)]
pub(crate) use online::collect;
pub use online::Batch;
use std::path::{Path, PathBuf};
use tokio::sync::{Mutex, MutexGuard};

pub fn article_service() -> impl ArticleService {
    article_service_impl::ArticleServiceImpl
}

pub fn set_article_video_project(directory: PathBuf) -> Result<(), &'static str> {
    x::article::set_article_video_project(directory)
}

/// Due article slot and browser settings from the same claim.
pub struct ScheduledRun {
    pub(super) settings: crate::models::browser::Settings,
    pub(super) slot: i64,
    pub(super) latest_slot: fn(&Path) -> ImportResult<Option<i64>>,
}

/// Import and collection share a single writer. Reserve it before the folder
/// picker opens, without holding a SQLite transaction while waiting for input.
pub fn with_job<T>(run: impl FnOnce() -> ImportResult<T>) -> ImportResult<T> {
    try_job(run)?.ok_or_else(|| "已有导入或采集任务正在进行".into())
}

fn try_job_lock() -> Option<MutexGuard<'static, ()>> {
    static JOB: Mutex<()> = Mutex::const_new(());
    JOB.try_lock().ok()
}

pub(super) fn job_lock() -> ImportResult<MutexGuard<'static, ()>> {
    try_job_lock().ok_or_else(|| "已有导入或采集任务正在进行".into())
}

pub(super) fn try_job<T>(run: impl FnOnce() -> ImportResult<T>) -> ImportResult<Option<T>> {
    let Some(_guard) = try_job_lock() else {
        return Ok(None);
    };
    run().map(Some)
}

#[cfg(any(test, feature = "test-support"))]
mod test_support;
#[cfg(test)]
pub(crate) use test_support::serve_replies;
#[cfg(any(test, feature = "test-support"))]
pub use test_support::{mock_browser, serve_tab};
#[cfg(any(test, feature = "test-support"))]
pub static JOB_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_job_is_rejected_and_failure_releases_slot() -> ImportResult<()> {
        let _serial = JOB_TEST.lock().unwrap();
        let result = with_job(|| with_job(|| Ok(())));
        assert_eq!(
            result.unwrap_err().to_string(),
            "已有导入或采集任务正在进行"
        );
        with_job(|| Ok(()))
    }
}
