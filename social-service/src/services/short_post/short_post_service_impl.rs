use super::{
    batch::{execute, manual_lease, prepare_task, try_lease, Lease, Prepared},
    library::read_media_with,
    LinkedPost, ShortPostService,
};
use crate::{
    models::{
        batch::TaskStatus,
        browser::Settings,
        short_post::{
            ArchivedShortPost, AuthorRecord, FetchRequest, FetchResult, FetchScope, ShortPost, Task,
        },
        ImportResult,
    },
    platforms::x::short_post::{
        self as platform,
        fxembed::{self, FxEmbedClient},
        media, xbrowser,
    },
    repositories::short_post as store,
    services::{account, browser},
};
use std::{
    collections::HashSet,
    num::NonZeroU32,
    ops::RangeInclusive,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

#[derive(Default)]
pub(super) struct ShortPostServiceImpl {
    pub(super) data_dir: Option<PathBuf>,
    pub(super) http: Option<FxEmbedClient>,
    pub(super) browser: Option<Settings>,
    pub(super) port_file: Option<PathBuf>,
    pub(super) previous_window: AtomicBool,
    #[cfg(test)]
    pub(super) fixture: Option<fn(FetchRequest) -> super::tests::Fetch>,
}

impl ShortPostService for ShortPostServiceImpl {
    fn shutdown_x_post_jobs(&self) -> bool {
        platform::shutdown_x_post_jobs()
    }

    async fn run_batch(
        &self,
        prepare: impl FnOnce() -> ImportResult<Option<Prepared>>,
        waiting: impl Fn(bool),
        changed: impl Fn(),
    ) -> ImportResult<Option<TaskStatus>> {
        let data = self.data_dir.as_deref().ok_or("未指定短文采集目录")?;
        let _browser = if let Some(settings) = &self.browser {
            Some(
                browser::acquire_reported(
                    settings,
                    || true,
                    |status| {
                        waiting(status);
                        true
                    },
                )
                .await?,
            )
        } else {
            None
        };
        match prepare()? {
            Some(task) => execute(data, task, self, changed).await.map(Some),
            None => Ok(None),
        }
    }

    async fn collect(&self, handle: &str, scope: FetchScope) -> ImportResult<FetchResult> {
        self.collect_for_task(
            self.data_dir.as_deref().ok_or("未指定短文采集目录")?,
            handle,
            scope,
            None,
            None,
        )
        .await
    }

    fn prepare_scheduled(
        &self,
        data: &Path,
        lease: Lease,
        from_ms: i64,
        to_ms: i64,
        batch_size: NonZeroU32,
    ) -> ImportResult<Option<Prepared>> {
        if from_ms > to_ms {
            return Err("短文定时采集的起始时间晚于结束时间".into());
        }
        let account_ids: Vec<_> = account::collectable_accounts(data)?
            .map(|author| author.id)
            .collect();
        prepare_task(
            data,
            lease,
            from_ms,
            to_ms,
            store::TaskSource::Scheduled {
                account_ids: &account_ids,
                batch_size,
            },
        )
    }

    fn prepare_authors(
        &self,
        data: &Path,
        lease: Lease,
        specified: Option<&[String]>,
        window: RangeInclusive<i64>,
    ) -> ImportResult<Prepared> {
        let handles = match specified {
            Some(handles) => account::require_collectable_handles(data, handles)?,
            None => account::accounts(data)?
                .into_iter()
                .map(|account| account.handle)
                .collect(),
        };
        if handles.is_empty() {
            return Err("请先在关注管理中启用 X 作者采集".into());
        }
        let (from_ms, to_ms) = window.into_inner();
        prepare_task(
            data,
            lease,
            from_ms,
            to_ms,
            store::TaskSource::ManualAuthors(&handles),
        )?
        .ok_or_else(|| "无法创建手动短文任务".into())
    }

    async fn archive_link(
        &self,
        data: &Path,
        handle: &str,
        post: Box<ShortPost>,
        changed: impl Fn(),
    ) -> ImportResult<(bool, Option<String>)> {
        let lease = manual_lease(data)?;
        let handle = account::require_collectable(data, handle)?.profile.handle;
        let to_ms = post.published_ms;
        let mut task = prepare_task(
            data,
            lease,
            to_ms,
            to_ms,
            store::TaskSource::ManualLink {
                handle: &handle,
                post_id: &post.id,
            },
        )?
        .ok_or("无法创建短文链接任务")?;
        task.post = Some(post);
        let id = task.id;
        let status = execute(data, task, self, changed).await?;
        let outcome = self
            .details(data, id)?
            .pop()
            .ok_or("未找到短文链接任务结果")?;
        if status != TaskStatus::Success {
            return Err(outcome
                .error
                .unwrap_or_else(|| "短文入库失败".into())
                .into());
        }
        Ok((outcome.added == 0, outcome.error))
    }

    /// Only between runs: startup or before claiming the next due window.
    fn recover(&self, data: &Path) -> ImportResult<()> {
        if let Some(lease) = try_lease(data)? {
            lease.recover(data)?;
        }
        Ok(())
    }

    fn history(&self, data: &Path, latest_only: bool) -> ImportResult<Vec<Task>> {
        store::history(data, latest_only)
    }

    fn screenshot(&self, data: &Path, id: i64, handle: &str) -> ImportResult<Vec<u8>> {
        crate::screenshots::post_screenshot(data, id, handle)
    }

    fn details(&self, data: &Path, id: i64) -> ImportResult<Vec<AuthorRecord>> {
        let mut rows = store::details(data, id)?;
        crate::screenshots::mark_post_screenshots(data, id, &mut rows);
        Ok(rows)
    }

    fn list_posts(&self, data: &Path) -> ImportResult<Vec<ArchivedShortPost>> {
        let mut posts = store::list_posts(data).map_err(|_| "无法读取已归档短文")?;
        for entry in &mut posts {
            let mut seen = HashSet::new();
            entry.reposters.retain(|author| {
                seen.insert(author.handle.trim_start_matches('@').to_ascii_lowercase())
            });
        }
        posts.sort_unstable_by(|a, b| {
            b.post
                .published_ms
                .cmp(&a.post.published_ms)
                .then_with(|| a.post.id.cmp(&b.post.id))
        });
        Ok(posts)
    }

    fn set_favorite(&self, data: &Path, id: &str, enabled: bool) -> ImportResult<()> {
        // The repository targets the top-level archive, not any nested quoted post.
        store::set_favorite(data, id, enabled)
    }

    async fn read_media(
        &self,
        data: PathBuf,
        id: String,
        depth: u32,
        position: u32,
        preview: bool,
    ) -> ImportResult<Vec<u8>> {
        read_media_with(
            data,
            id,
            depth,
            position,
            preview,
            |record, preview| async move { media::read(&record, preview).await },
        )
        .await
    }

    async fn lookup_link(&self, handle: &str, id: &str) -> ImportResult<LinkedPost> {
        let http = self.http.as_ref().ok_or("未指定短文采集配置")?;
        fxembed::lookup(http, handle, id).await
    }
}

impl ShortPostServiceImpl {
    pub(super) async fn collect_for_task(
        &self,
        data: &Path,
        handle: &str,
        scope: FetchScope,
        task: Option<i64>,
        window: Option<&mut xbrowser::BatchWindow>,
    ) -> ImportResult<FetchResult> {
        let account = account::require_collectable(data, handle)?;
        let request = FetchRequest {
            handle: account.profile.handle,
            scope,
        };
        #[cfg(test)]
        if let Some(fetch) = self.fixture {
            return fetch(request).await;
        }
        let Some(settings) = &self.browser else {
            let http = self.http.as_ref().ok_or("未指定短文采集配置")?;
            return fxembed::collect(http, request).await;
        };
        let mut image = None;
        let result = if let Some(window) = window {
            window
                .author(settings, self.port_file.as_deref(), request, &mut image)
                .await
        } else {
            xbrowser::fetch_author(
                settings,
                self.port_file.as_deref(),
                &self.previous_window,
                request,
                &xbrowser::JOBS,
                xbrowser::PAGE_LIMIT,
                &mut image,
            )
            .await
        };
        if let (Some(id), Some(bytes)) = (task, image) {
            crate::screenshots::save_post_screenshot(data, id, handle, &bytes);
        }
        result
    }
}
