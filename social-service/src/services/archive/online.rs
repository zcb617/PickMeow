use crate::{
    models::{
        archive::{filename, Collected, Resynced, Target},
        browser::Settings,
        ImportResult,
    },
    platforms::x,
    repositories::archive::{files, Library},
    screenshots,
    services::{account::require_collectable, browser, sync_settings},
};
use std::path::Path;
pub(super) mod author;
pub(super) mod batch;
pub(super) mod history;
pub(super) mod metrics;
pub(super) mod repair;
pub(super) mod shutdown;
pub use batch::Batch;
use shutdown::ARTICLE_JOBS;
#[cfg(test)]
pub(crate) mod tests;
fn target(data: &Path, input: &str) -> ImportResult<Target> {
    let (id, handle) = x::parse_target(input)?;
    let name = filename(&require_collectable(data, &handle)?.name);
    let url = x::post_url(&handle, &id);
    Ok(Target {
        id,
        handle,
        name,
        url,
    })
}

#[derive(Default)]
pub(super) struct Shots {
    names: Vec<String>,
    labels: Vec<String>,
}

impl Shots {
    fn save(&mut self, data: &Path, handle: &str, id: Option<&str>, image: &[u8], label: &str) {
        if let Ok(name) = screenshots::save(data, handle, id, image) {
            self.names.push(name);
            self.labels.push(label.into());
        }
    }
}

/// Shared single-URL job for manual collection and future scheduling.
#[cfg(test)]
pub(crate) async fn collect(
    data: &Path,
    port_file: Option<&Path>,
    url: &str,
) -> ImportResult<Collected> {
    use super::ArticleService;
    super::article_service()
        .collect_with_progress(data, port_file, url, |_| true)
        .await
}

// Author jobs pin both the browser and the publication observed in the column.
pub(super) async fn collect_one(
    data: &Path,
    port_file: Option<&Path>,
    url: &str,
    expected: Option<(&Settings, i64, Option<crate::models::metrics::Schedule>)>,
    shots: &mut Shots,
    waiting: impl Fn(bool) -> bool,
) -> ImportResult<(Collected, String)> {
    let target = target(data, url)?;
    let existing = Library::open(data)?.find(&target.id)?;
    if let Some(old) = existing.filter(|a| a.state == "full") {
        if !old
            .handle
            .eq_ignore_ascii_case(&format!("@{}", target.handle))
        {
            return Err("该链接的作者与库中原帖的作者不同，未更改本地内容，请检查链接".into());
        }
        let missing = old.blocks.into_iter().filter_map(|b| b.missing).collect();
        return Ok((
            Collected {
                id: target.id,
                existing: true,
                missing,
                restricted: false,
            },
            old.title,
        ));
    }
    let settings = match expected {
        Some((settings, ..)) => settings.clone(),
        None => browser::load(data)?,
    };
    let _browser = if expected.is_none() {
        Some(browser::acquire_reported(&settings, || true, waiting).await?)
    } else {
        None
    };
    let sync = sync_settings::load(data)?;
    let job = ARTICLE_JOBS.begin()?;
    let (root, stage) = files::stage(data, &target.name)?;
    let item = x::article::capture(
        settings,
        port_file,
        &target.handle,
        &target.url,
        x::article::ArticleWorkspace {
            data,
            folder: stage.path(),
            video_max_bytes: sync.video_max_bytes(),
            exiting: job.exiting(),
        },
        sync.article_timeout_seconds,
        (shots.names.len() < 6).then_some(|image: &[u8], label: &str| {
            shots.save(data, &target.handle, Some(&target.id), image, label);
        }),
    )
    .await?;
    if let Some((_, published, _)) = expected {
        if chrono::DateTime::parse_from_rfc3339(&item.published)?.timestamp_millis() != published {
            return Err(
                "专栏与原帖的发布时间不一致，为避免保存错误内容，本次未入库，请稍后重试".into(),
            );
        }
    }
    if item.url != target.url
        || !item.complete
        || (item.body.trim().is_empty() && !item.empty_body)
        || item.title.trim().is_empty()
    {
        return Err("未读到完整的原帖正文，本次未入库，请稍后重试".into());
    }
    let schedule = expected.and_then(|(_, _, plan)| plan);
    let initial = metrics::parse(item.collected.clone(), &item.metrics)?;
    // Preserve the initial archive timestamp for media recovery even if all counts are unknown.
    files::publish(
        data,
        &root,
        &target,
        stage,
        &item,
        schedule.filter(|_| initial.is_some()),
    )?;
    Ok((
        Collected {
            id: target.id,
            existing: false,
            missing: item.missing,
            restricted: item.restricted,
        },
        item.title,
    ))
}

pub(super) async fn resync_one(
    data: &Path,
    port_file: Option<&Path>,
    existing: &crate::models::archive::Article,
    waiting: impl Fn(bool) -> bool,
) -> ImportResult<Resynced> {
    let (parsed_id, handle) = x::parse_target(&existing.url)?;
    if parsed_id != existing.id
        || !handle.eq_ignore_ascii_case(existing.handle.trim_start_matches('@'))
    {
        return Err("原帖链接与本地文章或作者不一致，已保留现有版本，请检查原帖".into());
    }
    let author_dir = {
        let clean = filename(&existing.author);
        if clean.is_empty() {
            handle.clone()
        } else {
            clean
        }
    };
    let target = Target {
        id: parsed_id,
        url: x::post_url(&handle, &existing.id),
        handle,
        name: author_dir,
    };
    let settings = browser::load(data)?;
    let _browser = browser::acquire_reported(&settings, || true, waiting).await?;
    let sync = sync_settings::load(data)?;
    let job = ARTICLE_JOBS.begin()?;
    let (root, stage) = files::stage(data, &target.name)?;
    let item = x::article::capture(
        settings,
        port_file,
        &target.handle,
        &target.url,
        x::article::ArticleWorkspace {
            data,
            folder: stage.path(),
            video_max_bytes: sync.video_max_bytes(),
            exiting: job.exiting(),
        },
        sync.article_timeout_seconds,
        Some(|image: &[u8], _: &str| {
            let _ = screenshots::save(data, &target.handle, Some(&target.id), image);
        }),
    )
    .await?;
    let existing_has_body = !existing.body.trim().is_empty()
        || existing
            .blocks
            .iter()
            .any(|b| b.kind != "text" || b.text.as_deref().is_some_and(|t| !t.trim().is_empty()));
    if item.url != target.url
        || !item.complete
        || (item.body.trim().is_empty() && (!item.empty_body || existing_has_body))
        || item.title.trim().is_empty()
    {
        return Err("未读到完整的原帖正文，已保留原有版本，请稍后重试".into());
    }
    let (version_id, collected_ms) = files::publish_version(data, &root, &target, stage, &item)?;
    let library = Library::open(data)?;
    let versions = library.versions(data, &target.id)?;
    let article = super::video::with_video_sources(library.version_detail(&target.id, version_id)?);
    Ok(Resynced {
        id: target.id,
        version_id,
        collected_ms,
        missing: item.missing,
        restricted: item.restricted,
        versions,
        article,
    })
}
