mod media;

use super::{create, ShortPostService};
use crate::{
    models::{
        batch::TaskStatus,
        short_post::{AuthorRecord, FetchScope, PostMedia, ShortPost, Task},
        ImportResult,
    },
    repositories::short_post as store,
    services::account,
};
use chrono::Utc;
use std::{future::Future, num::NonZeroU32, ops::RangeInclusive, path::Path};

pub(crate) struct Lease {
    _guard: store::Lease,
}

pub(crate) fn try_lease(data: &Path) -> ImportResult<Option<Lease>> {
    Ok(store::lease(data)?.map(|guard| Lease { _guard: guard }))
}

impl Lease {
    pub(crate) fn recover(&self, data: &Path) -> ImportResult<()> {
        store::interrupt_open(data, now_ms(), "上次短文任务未正常结束")
    }
}

pub struct Prepared {
    id: i64,
    to_ms: i64,
    targets: Vec<store::Target>,
    post: Option<Box<ShortPost>>,
    lease: Lease,
}

impl Prepared {
    /// A failed schedule write may follow a successful DB claim. Clean it up before unlocking.
    pub(crate) fn abandon(self, data: &Path) -> ImportResult<()> {
        self.lease.recover(data)
    }
}

/// Claim a scheduled window; None means it was already claimed or another task is live.
#[cfg(any(test, feature = "test-support"))]
pub fn prepare(data: &Path, from_ms: i64, to_ms: i64) -> ImportResult<Option<Prepared>> {
    let Some(lease) = try_lease(data)? else {
        return Ok(None);
    };
    lease.recover(data)?;
    prepare_scheduled(
        data,
        lease,
        from_ms,
        to_ms,
        crate::models::schedule::PostPlan::default()
            .batch_size
            .try_into()?,
    )
}

pub(crate) fn prepare_scheduled(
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

fn prepare_task(
    data: &Path,
    lease: Lease,
    from_ms: i64,
    to_ms: i64,
    source: store::TaskSource<'_>,
) -> ImportResult<Option<Prepared>> {
    Ok(
        store::prepare(data, from_ms, to_ms, now_ms(), source)?.map(|(id, targets)| Prepared {
            id,
            to_ms,
            targets,
            post: None,
            lease,
        }),
    )
}

pub(in crate::services) fn manual_lease(data: &Path) -> ImportResult<Lease> {
    let lease = try_lease(data)?.ok_or("已有短文采集任务正在进行")?;
    lease.recover(data)?;
    Ok(lease)
}

pub(in crate::services) fn prepare_authors(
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

pub(in crate::services) async fn archive_link(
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
    let status = execute(data, task, changed).await?;
    let outcome = details(data, id)?.pop().ok_or("未找到短文链接任务结果")?;
    if status != TaskStatus::Success {
        return Err(outcome
            .error
            .unwrap_or_else(|| "短文入库失败".into())
            .into());
    }
    Ok((outcome.added == 0, outcome.error))
}

/// Run outside the schedule lock while keeping the task lease through finalization.
pub async fn execute(
    data: &Path,
    prepared: Prepared,
    changed: impl Fn(),
) -> ImportResult<TaskStatus> {
    execute_with_source(data, prepared, &create(data.to_path_buf()), changed).await
}

pub(in crate::services) async fn execute_with_source(
    data: &Path,
    prepared: Prepared,
    service: &ShortPostService,
    changed: impl Fn(),
) -> ImportResult<TaskStatus> {
    changed();
    let result = execute_with(
        data,
        prepared,
        service,
        |record, preview| async move {
            crate::platforms::x::short_post::media::read(&record, preview).await
        },
        &changed,
    )
    .await;
    changed();
    result
}

async fn execute_with<F>(
    data: &Path,
    mut prepared: Prepared,
    service: &ShortPostService,
    download: impl Fn(PostMedia, bool) -> F,
    changed: impl Fn(),
) -> ImportResult<TaskStatus>
where
    F: Future<Output = ImportResult<Vec<u8>>>,
{
    let id = prepared.id;
    let result = match collect_authors(data, &mut prepared, service, download, changed).await {
        Ok(status) => store::finish(data, id, status, now_ms(), None).map(|_| status),
        Err(error) => {
            match store::finish(
                data,
                id,
                TaskStatus::Failed,
                now_ms(),
                Some(&error.to_string()),
            ) {
                Ok(()) => Err(error),
                Err(end_error) => Err(format!("{error}；无法结束短文任务：{end_error}").into()),
            }
        }
    };
    if let Err(error) = &result {
        store::interrupt_open(data, now_ms(), &error.to_string())
            .map_err(|cleanup| format!("{error}；短文任务中断登记失败：{cleanup}"))?;
    }
    result
}

async fn collect_authors<F>(
    data: &Path,
    prepared: &mut Prepared,
    service: &ShortPostService,
    download: impl Fn(PostMedia, bool) -> F,
    changed: impl Fn(),
) -> ImportResult<TaskStatus>
where
    F: Future<Output = ImportResult<Vec<u8>>>,
{
    let (id, to_ms) = (prepared.id, prepared.to_ms);
    let mut success = false;
    let mut failed = false;
    for store::Target {
        account_id,
        handle,
        from_ms,
    } in std::mem::take(&mut prepared.targets)
    {
        store::begin_author(data, id, account_id)?;
        changed();
        let (posts, fetch_error) = if let Some(post) = prepared.post.take() {
            match account::require_collectable(data, &handle) {
                Ok(_) => (vec![*post], None),
                Err(error) => (vec![], Some(error.to_string())),
            }
        } else if from_ms > to_ms {
            // An existing checkpoint covers this due slot; never fetch or rewind it.
            (vec![], None)
        } else {
            match service
                .collect_for_task(&handle, FetchScope::TimeRange { from_ms, to_ms }, Some(id))
                .await
            {
                Ok(result) => (result.posts, result.warning),
                Err(error) => (vec![], Some(error.to_string())),
            }
        };
        let observed_ms = now_ms();
        let (media, media_warning) = media::archive(data, &posts, &download).await;
        let detail_error = match (&fetch_error, media_warning) {
            (Some(error), Some(warning)) => Some(format!("{error}；{warning}")),
            (Some(error), None) => Some(error.clone()),
            (None, warning) => warning,
        };
        let outcome = store::AuthorOutcome {
            posts,
            media,
            fetch_error: fetch_error.as_deref(),
            detail_error: detail_error.as_deref(),
        };
        match store::finish_author(data, id, account_id, observed_ms, outcome) {
            Ok(()) if fetch_error.is_none() => success = true,
            Ok(()) => failed = true,
            Err(error) => {
                // The result transaction and its new media rolled back. Record the write failure separately.
                let message = format!("短文入库失败：{error}");
                let outcome = store::AuthorOutcome {
                    posts: vec![],
                    media: store::AuthorMedia::new(data),
                    fetch_error: Some(&message),
                    detail_error: Some(&message),
                };
                store::finish_author(data, id, account_id, observed_ms, outcome).map_err(
                    |record_error| format!("{message}；无法记录作者失败：{record_error}"),
                )?;
                failed = true;
            }
        }
    }
    Ok(match (success, failed) {
        (_, false) => TaskStatus::Success,
        (true, true) => TaskStatus::Partial,
        (false, true) => TaskStatus::Failed,
    })
}

/// Only between runs: startup or before claiming the next due window.
pub fn recover(data: &Path) -> ImportResult<()> {
    if let Some(lease) = try_lease(data)? {
        lease.recover(data)?;
    }
    Ok(())
}

pub fn history(data: &Path, latest_only: bool) -> ImportResult<Vec<Task>> {
    store::history(data, latest_only)
}

pub use crate::services::archive::history::post_screenshot as screenshot;

pub fn details(data: &Path, id: i64) -> ImportResult<Vec<AuthorRecord>> {
    let mut rows = store::details(data, id)?;
    crate::services::archive::history::mark_post_screenshots(data, id, &mut rows);
    Ok(rows)
}

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

#[cfg(test)]
mod tests;
