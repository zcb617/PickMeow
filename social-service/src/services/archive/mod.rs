mod external;
#[cfg(feature = "test-support")]
pub use crate::repositories::archive::external::seed_api_fixture;
pub use external::{
    article_content, article_cover, article_image, article_video_frames, article_video_info,
    articles_batch, authors, latest_metrics, latest_metrics_batch, open_external_video,
    query_articles, ExternalVideoStream,
};
mod online;
mod video;
pub mod video_playback;
pub use video::{open_video, video_poster};

use crate::{
    models::{
        archive::{Article, ArticleVersion, Progress, Report, Row, SearchHit},
        ImportResult,
    },
    platforms::{browser, x},
    repositories::archive::{files, Action, Library},
};
#[cfg(test)]
pub(crate) use online::collect;
pub(super) use online::collect_with_progress;
pub use online::{
    history, metrics, repair_batch_media, repair_media, resync_article, shutdown_x_article_jobs,
    stop_author, sync_author, Batch,
};
use std::path::{Path, PathBuf};
use tokio::sync::{Mutex, MutexGuard};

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

pub(super) fn reserve_for_update(data: &Path) -> ImportResult<impl Send + Sync> {
    let guard = job_lock()?;
    let lease =
        crate::repositories::archive::history::lease(data)?.ok_or("正在采集或同步 X 长文")?;
    Ok((guard, lease))
}

pub fn list(data: &Path) -> ImportResult<Vec<Row>> {
    Library::open(data)?.list(data)
}

pub fn search(data: &Path, query: &str) -> ImportResult<Vec<SearchHit>> {
    Library::open(data)?.search(query)
}

pub fn set_favorite(data: &Path, id: &str, enabled: bool) -> ImportResult<()> {
    Library::open(data)?.set_favorite(id, enabled)
}

pub fn source_url(data: &Path, id: &str) -> ImportResult<String> {
    x::original_url(&Library::open(data)?.source_url(id)?, id)
}

pub fn open_source(data: &Path, id: &str) -> ImportResult<()> {
    browser::open(&source_url(data, id)?)?;
    Ok(())
}

pub fn detail(data: &Path, id: &str) -> ImportResult<Article> {
    Library::open(data)?
        .detail(id)
        .map(video::with_video_sources)
}

pub fn cover(data: &Path, id: &str) -> ImportResult<Option<Vec<u8>>> {
    Library::open(data)?.cover(id)
}

pub fn media(data: &Path, id: &str, position: i64) -> ImportResult<Vec<u8>> {
    Library::open(data)?.media(id, position)
}

pub fn versions(data: &Path, id: &str) -> ImportResult<Vec<ArticleVersion>> {
    Library::open(data)?.versions(data, id)
}

pub fn version_detail(data: &Path, id: &str, version_id: i64) -> ImportResult<Article> {
    Library::open(data)?
        .version_detail(id, version_id)
        .map(video::with_video_sources)
}

pub fn version_cover(data: &Path, id: &str, version_id: i64) -> ImportResult<Option<Vec<u8>>> {
    Library::open(data)?.version_cover(id, version_id)
}

pub fn version_media(
    data: &Path,
    id: &str,
    version_id: i64,
    position: i64,
) -> ImportResult<Vec<u8>> {
    Library::open(data)?.version_media(id, version_id, position)
}

/// Commit one folder at a time. An invalid article does not abort the batch.
pub fn run(data: &Path, root: &Path, notify: impl Fn(Progress)) -> ImportResult<Report> {
    let (root, folders) = files::folders(root)?;
    let mut report = Report {
        root: root.display().to_string(),
        ..Default::default()
    };
    report.counts.total = folders.len();
    notify(report.counts.clone());
    let mut library = Library::open(data)?;
    for dir in folders {
        let relative = dir
            .strip_prefix(&root)?
            .to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/");
        let result = if dir.to_str().is_none() {
            Err("目录名称不是有效的 UTF-8".into())
        } else {
            library.import(&root, &relative)
        };
        match result {
            Ok((action, warning)) => {
                match action {
                    Action::Added => report.counts.added += 1,
                    Action::Updated => report.counts.updated += 1,
                    Action::Skipped => report.counts.skipped += 1,
                }
                if let Some(warning) = warning {
                    report.issues.push(format!("{relative}：{warning}"));
                }
            }
            Err(e) => {
                report.counts.failed += 1;
                report.issues.push(format!("{relative}：{e}"));
            }
        }
        notify(report.counts.clone());
    }
    Ok(report)
}

#[cfg(any(test, feature = "test-support"))]
mod test_support;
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
