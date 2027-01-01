use super::{
    batch::{execute, manual_lease, prepare_task, try_lease, Lease, Prepared},
    external,
    library::read_media_with,
    LinkedPost, ShortPostService,
};
use crate::{
    models::{
        api::{self, QueryError, QueryResult},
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
    services::{account, browser, query},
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
    fn query_short_posts(
        &self,
        data: &Path,
        q: api::ShortPostQuery,
    ) -> QueryResult<api::ShortPostPage> {
        let limit = q.limit.unwrap_or(20);
        let offset = q.offset.unwrap_or(0);
        query::pagination(limit, q.order.as_deref())?;
        let sort = q.sort.as_deref().unwrap_or("published");
        if !matches!(
            sort,
            "published"
                | "views"
                | "likes"
                | "bookmarks"
                | "replies"
                | "reposts"
                | "quotes"
                | "collectedReplies"
        ) {
            return Err(QueryError::Invalid("排序字段无效"));
        }
        let from = q
            .from
            .as_deref()
            .map(|s| query::boundary(s, false))
            .transpose()?;
        let to =
            q.to.as_deref()
                .map(|s| query::boundary(s, true))
                .transpose()?;
        if matches!((from,to),(Some(a),Some(b)) if a>b) {
            return Err(QueryError::Invalid("起始时间不能晚于结束时间"));
        }
        let authors = query::terms(q.author.as_deref());
        let keyword = q.q.as_deref().unwrap_or_default().trim().to_lowercase();
        let thresholds = [
            ("views", q.min_views),
            ("likes", q.min_likes),
            ("bookmarks", q.min_bookmarks),
            ("replies", q.min_replies),
            ("reposts", q.min_reposts),
            ("quotes", q.min_quotes),
        ];
        let mut posts = store::read_external(data, None)?;
        posts.retain(|entry| {
            let p = &entry.archived.post;
            (authors.is_empty()
                || query::matches_author(&p.author, &authors)
                || (q.include_reposts.unwrap_or(false)
                    && entry
                        .archived
                        .reposters
                        .iter()
                        .any(|a| query::matches_author(a, &authors))))
                && from.is_none_or(|t| p.published_ms >= t)
                && to.is_none_or(|t| p.published_ms <= t)
                && external::text_matches(p, &keyword)
                && q.has_quote.is_none_or(|v| p.quote.is_some() == v)
                && q.favorite.is_none_or(|v| entry.archived.favorite == v)
                && thresholds.iter().all(|(field, min)| {
                    min.is_none_or(|min| {
                        external::metric(&p.metrics, field).is_some_and(|n| n >= min)
                    })
                })
        });
        let asc = q.order.as_deref() == Some("asc");
        posts.sort_by(|a, b| {
            let pa = &a.archived.post;
            let pb = &b.archived.post;
            let primary = match sort {
                "published" => query::compare(Some(pa.published_ms), Some(pb.published_ms), asc),
                "collectedReplies" => {
                    query::compare(Some(a.collected_count), Some(b.collected_count), asc)
                }
                field => query::compare(
                    external::metric(&pa.metrics, field),
                    external::metric(&pb.metrics, field),
                    asc,
                ),
            };
            primary
                .then_with(|| pb.published_ms.cmp(&pa.published_ms))
                .then_with(|| pb.id.cmp(&pa.id))
        });
        Ok(api::ShortPostPage {
            total: posts.len(),
            limit,
            offset,
            items: posts
                .into_iter()
                .skip(offset as usize)
                .take(limit as usize)
                .map(external::summary)
                .collect(),
        })
    }

    fn short_post_detail(&self, data: &Path, id: &str) -> QueryResult<api::ShortPostDetail> {
        query::id(id)?;
        let entry = store::read_external(data, Some(id))?
            .pop()
            .ok_or(QueryError::MediaNotFound("短文不存在"))?;
        Ok(external::detail(data, entry))
    }

    fn short_post_image(
        &self,
        data: &Path,
        id: &str,
        position: i64,
    ) -> QueryResult<api::ShortPostImage> {
        query::id(id)?;
        if position < 0 {
            return Err(QueryError::Invalid("图片位置无效"));
        }
        let entry = store::read_external(data, Some(id))?
            .pop()
            .ok_or(QueryError::MediaNotFound("短文不存在"))?;
        let missing = QueryError::MediaNotFound("图片不存在或未归档");
        let record = usize::try_from(position)
            .ok()
            .and_then(|i| entry.archived.post.media.get(i))
            .filter(|m| m.kind() == crate::models::short_post::PostMediaKind::Image)
            .ok_or(missing)?;
        let bytes = media::source(&media::archive_record(record), false)
            .and_then(|source| entry.local.read(data, id, &source))
            .ok_or(QueryError::MediaNotFound("图片不存在或未归档"))?;
        let mime_type = match crate::models::short_post::PostMediaFormat::Image.extension(&bytes) {
            Some("jpg") => "image/jpeg",
            Some("png") => "image/png",
            Some("gif") => "image/gif",
            Some("webp") => "image/webp",
            _ => return Err(QueryError::MediaNotFound("图片不存在或未归档")),
        };
        Ok(api::ShortPostImage {
            short_post_id: id.into(),
            position,
            mime_type,
            bytes,
        })
    }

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
