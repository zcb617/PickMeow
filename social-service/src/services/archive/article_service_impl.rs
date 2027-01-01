#[cfg(target_os = "linux")]
use super::external::{map_video_tool_error, round_seconds};
use super::{
    external::{open_validated_external_video, plan_video_timestamps, render},
    online::{
        author::{sync_at, STOP_AUTHOR},
        batch::Targets,
        collect_one,
        history::{self, evaluate},
        metrics::{failure, observe_article, present},
        repair::{repair_batch, repair_one, BrowserSession},
        resync_one,
        shutdown::{ARTICLE_JOBS, EXIT_WAIT},
        Shots,
    },
    video::{self, validated_video},
    video_playback::{
        Grant, PlaybackFile, VideoCancellation, VideoPlayback, VideoRead, MAX_PLAYBACKS,
        PLAYBACK_LIFETIME, UNAVAILABLE,
    },
    ArticleService, Batch, ExternalVideoStream, ScheduledRun,
};
use crate::models::{
    api::{self, QueryError, QueryResult},
    archive::{
        self, Article, ArticleVersion, AuthorReport, Collected, MediaRepair, RepairProgress,
        Report, Resynced, Row, SearchHit,
    },
    batch::{
        self, Attempt, Control, History, MediaProgress, MediaResult, Outcome, RunState, TaskRecord,
        Trigger,
    },
    collection::{self, Progress},
    metrics, ImportResult,
};
use crate::{
    platforms::{browser as system_browser, x},
    repositories::archive::{
        files, history as store,
        metrics::{self as metric_store, ResultEntry},
        Action, Library,
    },
    services::{account::require_collectable, browser, query::boundary},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use std::{
    collections::{hash_map::Entry, BTreeSet, HashMap, HashSet},
    ops::RangeInclusive,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Instant,
};
use tokio::sync::watch;

pub(super) struct ArticleServiceImpl;

impl ArticleService for ArticleServiceImpl {
    async fn collect_with_progress(
        &self,
        data: &Path,
        port_file: Option<&Path>,
        url: &str,
        waiting: impl Fn(bool) -> bool,
    ) -> ImportResult<Collected> {
        let target = x::parse_target(url)
            .map(|(id, handle)| format!("@{handle} · {id}"))
            .unwrap_or_else(|_| "单篇链接".into());
        let op = history::manual::start("article", target, None)?;
        let result = collect_one(data, port_file, url, None, &mut Shots::default(), waiting)
            .await
            .map(|(item, _)| item);
        history::manual::finish(data, op, result, |op, item| {
            op.article = Some(item.id.clone());
            op.summary = if item.existing {
                "已在库中"
            } else {
                "入库 1 篇"
            }
            .into();
            if !item.missing.is_empty() {
                op.summary
                    .push_str(&format!("，缺 {} 项媒体", item.missing.len()));
            }
        })
    }

    /// Manual article resync. Always re-fetches from the original X post without
    /// short-circuiting existing full articles, allows paused or unfollowed authors
    /// (matching manual metric sync), and appends a new immutable version & archive.
    async fn resync_article(
        &self,
        data: &Path,
        port_file: Option<&Path>,
        id: &str,
        waiting: impl Fn(bool) -> bool,
    ) -> ImportResult<Resynced> {
        let _lease = store::lease(data)?.ok_or("另一客户端正在采集")?;
        let existing = Library::open(data)?.find(id)?.ok_or("文章不存在")?;
        let mut op = history::manual::start(
            "article",
            format!("{} · {}", existing.handle, existing.id),
            Some(existing.id.clone()),
        )?;
        op.summary = "重新同步".into();
        let result = resync_one(data, port_file, &existing, waiting).await;
        history::manual::finish(data, op, result, |op, item| {
            op.article = Some(item.id.clone());
            op.summary = if item.missing.is_empty() {
                "重新同步，新增 1 个版本".into()
            } else {
                format!("重新同步，新增 1 个版本，缺 {} 项媒体", item.missing.len())
            };
        })
    }

    async fn sync_author(
        &self,
        data: &Path,
        port_file: Option<&Path>,
        handle: &str,
        window: RangeInclusive<i64>,
        progress: impl Fn(collection::Progress) -> bool,
    ) -> ImportResult<AuthorReport> {
        use history::manual;
        STOP_AUTHOR.store(false, Ordering::Relaxed);
        let op = manual::start(
            "author",
            format!("@{}", handle.trim_start_matches('@')),
            None,
        )?;
        let result = async {
            require_collectable(data, handle)?;
            let settings = browser::load(data)?;
            let ready = || !STOP_AUTHOR.load(Ordering::Relaxed);
            let _browser = browser::acquire_reported(&settings, ready, |waiting| {
                progress(Progress::BrowserWaiting { waiting })
            })
            .await?;
            sync_at(
                data,
                port_file,
                handle,
                Some((&settings, *window.end(), None)),
                Some(window),
                &mut Shots::default(),
                |event| ready() && !browser::exiting() && progress(Progress::Author(event)),
            )
            .await
        }
        .await;
        manual::finish(data, op, result, |op, report| {
            op.summary = format!(
                "入库 {} 篇，已有 {} 篇，付费跳过 {} 篇，失败 {} 篇",
                report.added, report.existing, report.skipped, report.failed
            );
            if let Some(reason) = &report.incomplete {
                op.outcome = if report.added > 0 {
                    "partial"
                } else {
                    "failed"
                }
                .into();
                op.message = Some(reason.clone());
            }
        })
    }

    fn stop_author(&self) {
        STOP_AUTHOR.store(true, Ordering::Relaxed);
    }

    fn shutdown_x_article_jobs(&self) -> bool {
        ARTICLE_JOBS.shutdown(EXIT_WAIT)
    }

    /// Manual only. Revalidate identity and eligibility before I/O and before publishing.
    /// A repeat after success is a no-op, with no browser requests or new snapshots.
    async fn repair_media(
        &self,
        data: &Path,
        port: Option<&Path>,
        id: &str,
        progress: impl FnMut(RepairProgress),
        waiting: impl Fn(bool) -> bool,
    ) -> ImportResult<MediaRepair> {
        let _lease = store::lease(data)?.ok_or("另一客户端正在采集")?;
        use history::manual;
        let op = manual::start("media", id.into(), Some(id.into()))?;
        let result = repair_one(
            data,
            port,
            id,
            None,
            progress,
            &mut BrowserSession::default(),
            waiting,
        )
        .await;
        manual::finish(data, op, result, |op, item| {
            manual::media(
                op,
                item.saved,
                item.saved + item.remaining.len(),
                &item.remaining,
            )
        })
    }

    /// Only retry missing media from newly archived articles of this run. Each article
    /// commits independently so closing the client never discards previous successes.
    async fn repair_batch_media(
        &self,
        data: &Path,
        port: Option<&Path>,
        id: i64,
        progress: impl FnMut(MediaProgress),
        waiting: impl Fn(bool) -> bool,
    ) -> ImportResult<MediaResult> {
        use history::manual;
        let _lease = store::lease(data)?.ok_or("另一客户端正在采集")?;
        let op = manual::start("media", format!("采集任务 #{id}"), None)?;
        let result = repair_batch(data, port, id, progress, waiting).await;
        manual::finish(data, op, result, |op, item| {
            manual::media(op, item.saved, item.planned, &item.issues)
        })
    }

    async fn execute_from(
        &self,
        batch: &Batch,
        data: &Path,
        port: Option<&Path>,
        trigger: Trigger,
        source: Option<i64>,
    ) -> ImportResult<()> {
        if trigger == Trigger::Scheduled {
            return Err("定时采集须先领取执行时点".into());
        }
        let targets = if trigger == Trigger::Retry {
            Targets::Retry(source)
        } else if source.is_some() {
            return Err("只有重试可指定原任务".into());
        } else {
            Targets::Roster
        };
        batch.dispatch(data, port, trigger, targets, None).await
    }

    async fn execute_manual(
        &self,
        batch: &Batch,
        data: &Path,
        port: Option<&Path>,
        handles: Option<&[String]>,
        window: RangeInclusive<i64>,
    ) -> ImportResult<()> {
        batch
            .dispatch(
                data,
                port,
                Trigger::Manual,
                Targets::Manual(handles, window),
                None,
            )
            .await
    }

    async fn scheduled(
        &self,
        batch: &Batch,
        data: &Path,
        port: Option<&Path>,
        run: ScheduledRun,
    ) -> ImportResult<()> {
        batch
            .dispatch(data, port, Trigger::Scheduled, Targets::Roster, Some(run))
            .await
    }

    fn control(&self, batch: &Batch, action: Control) {
        let mut signal = batch.signal.lock().unwrap();
        if *signal != Control::Stop {
            *signal = action;
        }
    }

    /// Commit one folder at a time. An invalid article does not abort the batch.
    fn run(
        &self,
        data: &Path,
        root: &Path,
        notify: impl Fn(archive::Progress),
    ) -> ImportResult<Report> {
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

    fn list(&self, data: &Path) -> ImportResult<Vec<Row>> {
        Library::open(data)?.list(data)
    }

    fn search(&self, data: &Path, query: &str) -> ImportResult<Vec<SearchHit>> {
        Library::open(data)?.search(query)
    }

    fn set_favorite(&self, data: &Path, id: &str, enabled: bool) -> ImportResult<()> {
        Library::open(data)?.set_favorite(id, enabled)
    }

    fn source_url(&self, data: &Path, id: &str) -> ImportResult<String> {
        x::original_url(&Library::open(data)?.source_url(id)?, id)
    }

    fn open_source(&self, data: &Path, id: &str) -> ImportResult<()> {
        system_browser::open(&self.source_url(data, id)?)?;
        Ok(())
    }

    fn detail(&self, data: &Path, id: &str) -> ImportResult<Article> {
        Library::open(data)?
            .detail(id)
            .map(video::with_video_sources)
    }

    fn cover(&self, data: &Path, id: &str) -> ImportResult<Option<Vec<u8>>> {
        Library::open(data)?.cover(id)
    }

    fn media(&self, data: &Path, id: &str, position: i64) -> ImportResult<Vec<u8>> {
        Library::open(data)?.media(id, position)
    }

    fn versions(&self, data: &Path, id: &str) -> ImportResult<Vec<ArticleVersion>> {
        Library::open(data)?.versions(data, id)
    }

    fn version_detail(&self, data: &Path, id: &str, version_id: i64) -> ImportResult<Article> {
        Library::open(data)?
            .version_detail(id, version_id)
            .map(video::with_video_sources)
    }

    fn version_cover(
        &self,
        data: &Path,
        id: &str,
        version_id: i64,
    ) -> ImportResult<Option<Vec<u8>>> {
        Library::open(data)?.version_cover(id, version_id)
    }

    fn version_media(
        &self,
        data: &Path,
        id: &str,
        version_id: i64,
        position: i64,
    ) -> ImportResult<Vec<u8>> {
        Library::open(data)?.version_media(id, version_id, position)
    }

    fn recover(&self, data: &Path) -> ImportResult<()> {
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
    fn history_list(&self, data: &Path) -> ImportResult<batch::History> {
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

    fn task_history(&self, data: &Path) -> ImportResult<batch::History<TaskRecord>> {
        let history = self.history_list(data)?;
        Ok(History {
            records: history.records.into_iter().map(evaluate).collect(),
            prior: history.prior,
            operations: history.operations,
            pending: history.pending,
        })
    }

    fn details(&self, data: &Path, id: i64) -> ImportResult<Vec<Attempt>> {
        store::attempts(data, id)
    }

    fn screenshot(
        &self,
        data: &Path,
        id: i64,
        sequence: usize,
        index: usize,
    ) -> ImportResult<Vec<u8>> {
        let name = store::screenshot_name(data, id, sequence, index)?;
        crate::screenshots::read(data, &name)
    }

    fn history(&self, data: &Path, id: &str) -> ImportResult<metrics::History> {
        Ok(present(metric_store::history(data, id)?))
    }

    async fn sync_one(
        &self,
        data: &Path,
        port: Option<&Path>,
        id: &str,
        waiting: impl Fn(bool) -> bool,
    ) -> ImportResult<metrics::History> {
        let _lease = store::lease(data)?.ok_or("另一客户端正在采集")?;
        let a = metric_store::candidates(data, Some(id), None)?
            .pop()
            .ok_or("文章不存在")?;
        let result = match browser::load(data) {
            Ok(settings) => {
                let _browser = browser::acquire_reported(&settings, || true, waiting).await?;
                let mut page = x::article::ReviewPage::default();
                let observed = observe_article(&mut page, port, &settings, &a).await;
                match page.close().await.and(observed) {
                    Ok(s) => {
                        metric_store::record(data, id, None, ResultEntry::Success(&s))?;
                        Ok(())
                    }
                    Err(e) => Err(e),
                }
            }
            Err(error) => Err(error),
        };
        if let Err(e) = result {
            let f = failure(&a, e.to_string())?;
            metric_store::record(data, id, None, ResultEntry::Failed(&f))?;
            return Err(e);
        }
        self.history(data, id)
    }

    fn video_poster(
        &self,
        data: &Path,
        id: &str,
        version_id: Option<i64>,
        position: i64,
    ) -> ImportResult<Vec<u8>> {
        let video = validated_video(data, id, version_id, position)?;
        #[cfg(target_os = "linux")]
        {
            let (file, format, len) = video.into_input();
            Ok(crate::platforms::archive_video::poster(file, format, len))
        }
        #[cfg(not(target_os = "linux"))]
        {
            drop(video);
            Ok(Vec::new())
        }
    }

    fn open_video(
        &self,
        data: &Path,
        id: &str,
        version_id: Option<i64>,
        position: i64,
    ) -> ImportResult<()> {
        let video = validated_video(data, id, version_id, position)?;
        #[cfg(target_os = "linux")]
        {
            let (file, format, len) = video.into_input();
            Ok(crate::platforms::archive_video::open(file, format, len)?)
        }
        #[cfg(not(target_os = "linux"))]
        {
            drop(video);
            Err("当前系统不支持从工作台启动外部视频播放器".into())
        }
    }

    async fn start(
        &self,
        playback: &VideoPlayback,
        data: PathBuf,
        id: String,
        version_id: Option<i64>,
        position: i64,
    ) -> ImportResult<String> {
        let generation = playback.sessions.lock().unwrap().generation;
        let _opening = playback
            .openings
            .try_acquire()
            .map_err(|_| "正在打开其他视频，请重试")?;
        let video =
            tokio::task::spawn_blocking(move || validated_video(&data, &id, version_id, position))
                .await
                .map_err(|_| UNAVAILABLE)??;
        let mut random = [0u8; 32];
        getrandom::fill(&mut random).map_err(|_| UNAVAILABLE)?;
        let id = URL_SAFE_NO_PAD.encode(random);
        let mut sessions = playback.sessions.lock().unwrap();
        if sessions.generation != generation {
            return Err("本次播放已关闭".into());
        }
        let now = Instant::now();
        sessions.grants.retain(|_, grant| grant.expires > now);
        if sessions.grants.len() >= MAX_PLAYBACKS {
            return Err("正在播放的视频过多，请先关闭其他视频".into());
        }
        let Entry::Vacant(entry) = sessions.grants.entry(id.clone()) else {
            return Err(UNAVAILABLE.into());
        };
        entry.insert(Grant {
            file: Arc::new(PlaybackFile {
                len: video.byte_len(),
                mime: video.expected_mime(),
                file: Mutex::new(video),
            }),
            revoke: watch::channel(()).0,
            expires: now + PLAYBACK_LIFETIME,
        });
        Ok(id)
    }

    fn open(&self, playback: &VideoPlayback, id: &str) -> Option<VideoRead> {
        let mut sessions = playback.sessions.lock().unwrap();
        let grant = sessions.grants.get(id)?;
        if grant.expires <= Instant::now() {
            sessions.grants.remove(id);
            return None;
        }
        Some(VideoRead {
            file: Arc::downgrade(&grant.file),
            len: grant.file.len,
            mime: grant.file.mime,
            cancellation: VideoCancellation {
                revoked: grant.revoke.subscribe(),
                expires: grant.expires,
            },
        })
    }

    fn stop(&self, playback: &VideoPlayback, id: &str) {
        playback.sessions.lock().unwrap().grants.remove(id);
    }

    fn stop_all(&self, playback: &VideoPlayback) {
        let mut sessions = playback.sessions.lock().unwrap();
        sessions.generation = sessions.generation.wrapping_add(1);
        sessions.grants.clear();
    }

    fn expire(&self, playback: &VideoPlayback) {
        let now = Instant::now();
        playback
            .sessions
            .lock()
            .unwrap()
            .grants
            .retain(|_, grant| grant.expires > now);
    }

    fn authors(&self, data: &Path, q: api::AuthorQuery) -> QueryResult<Vec<api::AuthorSummary>> {
        if q.only_with_articles.is_some() && q.only_with_content.is_some() {
            return Err(QueryError::Invalid(
                "onlyWithArticles 与 onlyWithContent 不可同时传入",
            ));
        }
        Ok(Library::open_readonly(data)?.authors(&q)?)
    }

    fn query_articles(&self, data: &Path, q: api::ArticleQuery) -> QueryResult<api::ArticlePage> {
        q.validate()?;
        let from = q.from.as_deref().map(|s| boundary(s, false)).transpose()?;
        let to = q.to.as_deref().map(|s| boundary(s, true)).transpose()?;
        if matches!((from,to),(Some(start),Some(end)) if start>end) {
            return Err(QueryError::Invalid("起始时间不能晚于结束时间"));
        }
        Ok(Library::open(data)?.query_articles(&q, from, to)?)
    }

    fn article_content(&self, data: &Path, id: &str) -> QueryResult<api::ArticleContent> {
        render(&mut Library::open(data)?, id)
    }

    fn article_cover(&self, data: &Path, id: &str) -> QueryResult<api::ArticleImage> {
        Library::open(data)?.external_cover(id)
    }

    fn article_image(
        &self,
        data: &Path,
        id: &str,
        position: i64,
    ) -> QueryResult<api::ArticleImage> {
        if position < 0 {
            return Err(QueryError::Invalid("图片位置无效"));
        }
        Library::open(data)?.external_image(id, position)
    }

    fn open_external_video(
        &self,
        data: &Path,
        id: &str,
        position: i64,
    ) -> QueryResult<ExternalVideoStream> {
        let video = open_validated_external_video(data, id, position)?;
        let len = video.byte_len();
        let mime = video.expected_mime();
        Ok(ExternalVideoStream {
            file: Arc::new(Mutex::new(video)),
            len,
            mime,
        })
    }

    fn article_video_info(
        &self,
        data: &Path,
        id: &str,
        position: i64,
        cancel: &AtomicBool,
    ) -> QueryResult<api::ArticleVideoInfo> {
        let video = open_validated_external_video(data, id, position)?;
        let bytes = video.byte_len();
        let mime_type = video.expected_mime();
        #[cfg(target_os = "linux")]
        {
            let (file, format, len) = video.into_input();
            let probe = crate::platforms::archive_video::probe(file, format, len, cancel)
                .map_err(map_video_tool_error)?;
            Ok(api::ArticleVideoInfo {
                article_id: id.to_owned(),
                position,
                mime_type,
                bytes,
                duration_seconds: round_seconds(probe.duration_seconds),
                width: probe.width,
                height: probe.height,
                has_audio: probe.has_audio,
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            drop((video, bytes, mime_type, cancel));
            Err(QueryError::Unavailable("当前系统不支持读取视频元信息"))
        }
    }

    fn article_video_frames(
        &self,
        data: &Path,
        id: &str,
        position: i64,
        count: Option<usize>,
        timestamps: Option<Vec<f64>>,
        cancel: &AtomicBool,
    ) -> QueryResult<api::ArticleVideoFrames> {
        // Reject obvious argument errors before touching disk or FFmpeg.
        let _ = plan_video_timestamps(None, count, timestamps.as_deref())?;
        let video = open_validated_external_video(data, id, position)?;
        #[cfg(target_os = "linux")]
        {
            let (file, format, len) = video.into_input();
            let extracted = crate::platforms::archive_video::probe_and_extract_frames(
                file,
                format,
                len,
                cancel,
                |probe| plan_video_timestamps(probe.duration_seconds, count, timestamps.as_deref()),
                map_video_tool_error,
            )?;
            let frames = extracted
                .frames
                .into_iter()
                .map(|(timestamp_seconds, bytes)| api::ArticleVideoFrame {
                    timestamp_seconds,
                    mime_type: "image/jpeg",
                    bytes,
                })
                .collect();
            Ok(api::ArticleVideoFrames {
                article_id: id.to_owned(),
                position,
                duration_seconds: round_seconds(extracted.probe.duration_seconds),
                frames,
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            drop((video, count, timestamps, cancel));
            Err(QueryError::Unavailable("当前系统不支持提取视频帧"))
        }
    }

    fn articles_batch(
        &self,
        data: &Path,
        ids: Option<Vec<String>>,
        filter: Option<api::ArticleQuery>,
        limit: Option<u32>,
    ) -> QueryResult<api::ArticlesBatchResult> {
        let ids = match (ids, filter) {
            (Some(ids), None) if limit.is_none() && (1..=20).contains(&ids.len()) => ids,
            (None, Some(mut q))
                if q.offset.is_none()
                    && q.limit.is_none()
                    && (1..=20).contains(&limit.unwrap_or(10)) =>
            {
                q.limit = Some(limit.unwrap_or(10));
                self.query_articles(data, q)?
                    .items
                    .into_iter()
                    .map(|a| a.id)
                    .collect()
            }
            _ => {
                return Err(QueryError::Invalid(
                    "请传入 1 至 20 个 ids，或 filter 和可选的 limit（1 至 20），不可同时传入",
                ))
            }
        };
        let mut seen = HashSet::new();
        let mut items = vec![];
        let mut missing_ids = vec![];
        let mut lib = Library::open(data)?;
        for id in ids {
            if !seen.insert(id.clone()) {
                continue;
            }
            match render(&mut lib, &id) {
                Ok(item) => items.push(item),
                Err(QueryError::NotFound) => missing_ids.push(id),
                Err(e) => return Err(e),
            }
        }
        Ok(api::ArticlesBatchResult { items, missing_ids })
    }

    fn latest_metrics_batch(
        &self,
        data: &Path,
        ids: &[String],
    ) -> QueryResult<Vec<api::ArticleMetricsEntry>> {
        if !(1..=100).contains(&ids.len()) {
            return Err(QueryError::Invalid("互动查询须提供 1 至 100 个 ID"));
        }
        Ok(Library::open(data)?.latest_metrics(ids)?)
    }

    fn latest_metrics(
        &self,
        data: &Path,
        id: &str,
    ) -> QueryResult<Option<api::ArticleLatestMetrics>> {
        let row = self
            .latest_metrics_batch(data, &[id.into()])?
            .pop()
            .ok_or(QueryError::Internal)?;
        if row.found {
            Ok(row.metrics)
        } else {
            Err(QueryError::NotFound)
        }
    }
}
