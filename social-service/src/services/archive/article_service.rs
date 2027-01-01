use super::{
    video_playback::{VideoPlayback, VideoRead},
    Batch, ExternalVideoStream, ScheduledRun,
};
use crate::models::{
    api::{self, QueryResult},
    archive::{
        self, Article, ArticleVersion, AuthorReport, Collected, MediaRepair, RepairProgress,
        Report, Resynced, Row, SearchHit,
    },
    batch::{self, Attempt, Control, MediaProgress, MediaResult, TaskRecord, Trigger},
    collection, metrics, ImportResult,
};
use std::{
    future::Future,
    ops::RangeInclusive,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

pub trait ArticleService: Send + Sync {
    fn collect_with_progress(
        &self,
        data: &Path,
        port_file: Option<&Path>,
        url: &str,
        waiting: impl Fn(bool) -> bool,
    ) -> impl Future<Output = ImportResult<Collected>>;
    fn resync_article(
        &self,
        data: &Path,
        port_file: Option<&Path>,
        id: &str,
        waiting: impl Fn(bool) -> bool,
    ) -> impl Future<Output = ImportResult<Resynced>>;

    fn sync_author(
        &self,
        data: &Path,
        port_file: Option<&Path>,
        handle: &str,
        window: RangeInclusive<i64>,
        progress: impl Fn(collection::Progress) -> bool,
    ) -> impl Future<Output = ImportResult<AuthorReport>>;
    fn stop_author(&self);

    fn shutdown_x_article_jobs(&self) -> bool;

    fn repair_media(
        &self,
        data: &Path,
        port: Option<&Path>,
        id: &str,
        progress: impl FnMut(RepairProgress),
        waiting: impl Fn(bool) -> bool,
    ) -> impl Future<Output = ImportResult<MediaRepair>>;
    fn repair_batch_media(
        &self,
        data: &Path,
        port: Option<&Path>,
        id: i64,
        progress: impl FnMut(MediaProgress),
        waiting: impl Fn(bool) -> bool,
    ) -> impl Future<Output = ImportResult<MediaResult>>;

    fn execute_from(
        &self,
        batch: &Batch,
        data: &Path,
        port: Option<&Path>,
        trigger: Trigger,
        source: Option<i64>,
    ) -> impl Future<Output = ImportResult<()>>;
    fn execute_manual(
        &self,
        batch: &Batch,
        data: &Path,
        port: Option<&Path>,
        handles: Option<&[String]>,
        window: RangeInclusive<i64>,
    ) -> impl Future<Output = ImportResult<()>>;
    fn scheduled(
        &self,
        batch: &Batch,
        data: &Path,
        port: Option<&Path>,
        run: ScheduledRun,
    ) -> impl Future<Output = ImportResult<()>>;
    fn control(&self, batch: &Batch, action: Control);

    fn run(
        &self,
        data: &Path,
        root: &Path,
        notify: impl Fn(archive::Progress),
    ) -> ImportResult<Report>;
    fn list(&self, data: &Path) -> ImportResult<Vec<Row>>;
    fn search(&self, data: &Path, query: &str) -> ImportResult<Vec<SearchHit>>;
    fn set_favorite(&self, data: &Path, id: &str, enabled: bool) -> ImportResult<()>;
    fn source_url(&self, data: &Path, id: &str) -> ImportResult<String>;
    fn open_source(&self, data: &Path, id: &str) -> ImportResult<()>;
    fn detail(&self, data: &Path, id: &str) -> ImportResult<Article>;
    fn cover(&self, data: &Path, id: &str) -> ImportResult<Option<Vec<u8>>>;
    fn media(&self, data: &Path, id: &str, position: i64) -> ImportResult<Vec<u8>>;
    fn versions(&self, data: &Path, id: &str) -> ImportResult<Vec<ArticleVersion>>;
    fn version_detail(&self, data: &Path, id: &str, version_id: i64) -> ImportResult<Article>;
    fn version_cover(
        &self,
        data: &Path,
        id: &str,
        version_id: i64,
    ) -> ImportResult<Option<Vec<u8>>>;
    fn version_media(
        &self,
        data: &Path,
        id: &str,
        version_id: i64,
        position: i64,
    ) -> ImportResult<Vec<u8>>;

    fn recover(&self, data: &Path) -> ImportResult<()>;
    fn history_list(&self, data: &Path) -> ImportResult<batch::History>;
    fn task_history(&self, data: &Path) -> ImportResult<batch::History<TaskRecord>>;
    fn details(&self, data: &Path, id: i64) -> ImportResult<Vec<Attempt>>;
    fn screenshot(
        &self,
        data: &Path,
        id: i64,
        sequence: usize,
        index: usize,
    ) -> ImportResult<Vec<u8>>;

    fn history(&self, data: &Path, id: &str) -> ImportResult<metrics::History>;
    fn sync_one(
        &self,
        data: &Path,
        port: Option<&Path>,
        id: &str,
        waiting: impl Fn(bool) -> bool,
    ) -> impl Future<Output = ImportResult<metrics::History>>;

    fn video_poster(
        &self,
        data: &Path,
        id: &str,
        version_id: Option<i64>,
        position: i64,
    ) -> ImportResult<Vec<u8>>;
    fn open_video(
        &self,
        data: &Path,
        id: &str,
        version_id: Option<i64>,
        position: i64,
    ) -> ImportResult<()>;

    fn start(
        &self,
        playback: &VideoPlayback,
        data: PathBuf,
        id: String,
        version_id: Option<i64>,
        position: i64,
    ) -> impl Future<Output = ImportResult<String>> + Send;
    fn open(&self, playback: &VideoPlayback, id: &str) -> Option<VideoRead>;
    fn stop(&self, playback: &VideoPlayback, id: &str);
    fn stop_all(&self, playback: &VideoPlayback);
    fn expire(&self, playback: &VideoPlayback);

    fn authors(&self, data: &Path, q: api::AuthorQuery) -> QueryResult<Vec<api::AuthorSummary>>;
    fn query_articles(&self, data: &Path, q: api::ArticleQuery) -> QueryResult<api::ArticlePage>;
    fn article_content(&self, data: &Path, id: &str) -> QueryResult<api::ArticleContent>;
    fn article_cover(&self, data: &Path, id: &str) -> QueryResult<api::ArticleImage>;
    fn article_image(&self, data: &Path, id: &str, position: i64)
        -> QueryResult<api::ArticleImage>;
    fn open_external_video(
        &self,
        data: &Path,
        id: &str,
        position: i64,
    ) -> QueryResult<ExternalVideoStream>;
    fn article_video_info(
        &self,
        data: &Path,
        id: &str,
        position: i64,
        cancel: &AtomicBool,
    ) -> QueryResult<api::ArticleVideoInfo>;
    fn article_video_frames(
        &self,
        data: &Path,
        id: &str,
        position: i64,
        count: Option<usize>,
        timestamps: Option<Vec<f64>>,
        cancel: &AtomicBool,
    ) -> QueryResult<api::ArticleVideoFrames>;
    fn articles_batch(
        &self,
        data: &Path,
        ids: Option<Vec<String>>,
        filter: Option<api::ArticleQuery>,
        limit: Option<u32>,
    ) -> QueryResult<api::ArticlesBatchResult>;
    fn latest_metrics_batch(
        &self,
        data: &Path,
        ids: &[String],
    ) -> QueryResult<Vec<api::ArticleMetricsEntry>>;
    fn latest_metrics(
        &self,
        data: &Path,
        id: &str,
    ) -> QueryResult<Option<api::ArticleLatestMetrics>>;
}
