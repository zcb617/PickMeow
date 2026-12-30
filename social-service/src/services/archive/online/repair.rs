use super::{browser, require_collectable, sync_settings, target, x, ImportResult, Library};
use crate::{
    models::{
        archive::{Article, Interruption, MediaGap, MediaRepair, MediaSlot, RepairProgress},
        batch::{MediaProgress, MediaResult},
        browser::Settings,
    },
    repositories::archive::{history as store, repair::Workspace},
};
use std::path::Path;

#[derive(Default)]
struct BrowserSession(Option<(Settings, browser::Use)>);

impl BrowserSession {
    async fn settings(
        &mut self,
        data: &Path,
        waiting: impl Fn(bool) -> bool,
    ) -> ImportResult<Settings> {
        if let Some((settings, _)) = &self.0 {
            return Ok(settings.clone());
        }
        let settings = browser::load(data)?;
        let permit = browser::acquire_reported(&settings, || true, waiting).await?;
        self.0 = Some((settings.clone(), permit));
        Ok(settings)
    }
}

fn missing(article: &Article, (cover, avatar): (bool, bool)) -> Vec<MediaGap> {
    let mut gaps = Vec::new();
    let mut add = |slot, stem, source| {
        gaps.push(MediaGap {
            slot,
            stem,
            source,
            saved: None,
            reason: String::new(),
        })
    };
    let (mut images, mut videos) = (0, 0);
    for (i, b) in article.blocks.iter().enumerate() {
        let (slot, stem) = match b.kind.as_str() {
            "image" => {
                images += 1;
                (MediaSlot::Image(i), format!("图片/{images:03}"))
            }
            "video" => {
                videos += 1;
                (MediaSlot::Video(i), format!("视频/{videos:03}"))
            }
            _ => continue,
        };
        if b.missing.is_some() {
            add(slot, stem, b.url.clone());
        }
    }
    if cover {
        add(MediaSlot::Cover, "封面".into(), None);
    }
    if avatar {
        add(MediaSlot::Avatar, "头像".into(), None);
    }
    gaps
}

/// Manual only. Revalidate identity and eligibility before I/O and before publishing.
/// A repeat after success is a no-op, with no browser requests or new snapshots.
pub async fn repair_media(
    data: &Path,
    port: Option<&Path>,
    id: &str,
    progress: impl FnMut(RepairProgress),
    waiting: impl Fn(bool) -> bool,
) -> ImportResult<MediaRepair> {
    let _lease = store::lease(data)?.ok_or("另一客户端正在采集")?;
    use super::history::manual;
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

async fn repair_one(
    data: &Path,
    port: Option<&Path>,
    id: &str,
    run: Option<i64>,
    mut progress: impl FnMut(RepairProgress),
    session: &mut BrowserSession,
    waiting: impl Fn(bool) -> bool,
) -> ImportResult<MediaRepair> {
    let article = Library::open(data)?.detail(id)?;
    let origin = target(data, &article.url)?;
    if article.state != "full"
        || origin.id != id
        || origin.url != article.url
        || article.handle != format!("@{}", origin.handle)
    {
        return Err("需要先取得完整的 X 长文才能补采媒体，请先重新同步原帖".into());
    }
    let job = super::ARTICLE_JOBS.begin()?;
    let workspace = Workspace::open(data, &article)?;
    let mut gaps = missing(&article, workspace.missing_extras());
    let mut restricted = false;
    if !gaps.is_empty() {
        let video_max_bytes = sync_settings::load(data)?.video_max_bytes();
        let settings = session.settings(data, waiting).await?;
        progress(RepairProgress::Connecting);
        restricted = x::article::repair(
            settings,
            port,
            &article,
            &mut gaps,
            x::article::ArticleWorkspace {
                data,
                folder: workspace.folder(),
                video_max_bytes,
                exiting: job.exiting(),
            },
            &mut progress,
        )
        .await?;
    }
    let remaining: Vec<_> = gaps
        .iter()
        .filter(|gap| gap.saved.is_none())
        .map(|gap| format!("{}：{}", gap.stem, gap.reason))
        .collect();
    let saved = gaps.len() - remaining.len();
    if saved > 0 {
        progress(RepairProgress::Saving {
            downloaded: saved,
            total: gaps.len(),
        });
        require_collectable(data, &origin.handle)?;
        workspace.commit(data, &article, &gaps, run)?;
    }
    Ok(MediaRepair {
        saved,
        remaining,
        restricted,
    })
}

/// Only retry missing media from newly archived articles of this run. Each article
/// commits independently so closing the client never discards previous successes.
pub async fn repair_batch_media(
    data: &Path,
    port: Option<&Path>,
    id: i64,
    progress: impl FnMut(MediaProgress),
    waiting: impl Fn(bool) -> bool,
) -> ImportResult<MediaResult> {
    use super::history::manual;
    let _lease = store::lease(data)?.ok_or("另一客户端正在采集")?;
    let op = manual::start("media", format!("采集任务 #{id}"), None)?;
    let result = repair_batch(data, port, id, progress, waiting).await;
    manual::finish(data, op, result, |op, item| {
        manual::media(op, item.saved, item.planned, &item.issues)
    })
}

async fn repair_batch(
    data: &Path,
    port: Option<&Path>,
    id: i64,
    mut progress: impl FnMut(MediaProgress),
    waiting: impl Fn(bool) -> bool,
) -> ImportResult<MediaResult> {
    let work = store::media::pending(data, id)?;
    let planned = work.iter().map(|(_, _, count)| count).sum();
    let mut result = MediaResult {
        planned,
        saved: 0,
        issues: vec![],
    };
    if planned == 0 {
        return Ok(result);
    }
    store::media::start(data, id, planned)?;
    let mut session = BrowserSession::default();
    for (index, (article, title, _)) in work.iter().enumerate() {
        if browser::exiting() {
            break;
        }
        let outcome = repair_one(
            data,
            port,
            article,
            Some(id),
            |event| {
                progress(MediaProgress {
                    planned,
                    saved: result.saved,
                    index: index + 1,
                    articles: work.len(),
                    title: title.clone(),
                    progress: event,
                })
            },
            &mut session,
            &waiting,
        )
        .await;
        match outcome {
            Ok(item) => {
                result.saved += item.saved;
                if !item.remaining.is_empty() {
                    result
                        .issues
                        .push(format!("《{title}》{}", item.remaining.join("；")));
                }
                if item.restricted {
                    result.issues.push(
                        "X 暂时限制媒体下载，已停止本轮补采，已有内容保留，请稍后重试".into(),
                    );
                    break;
                }
            }
            Err(error) if error.is::<browser::WaitStopped>() => return Err(error),
            Err(error) => {
                result.issues.push(format!("《{title}》{error}"));
                if matches!(
                    error.downcast_ref::<Interruption>(),
                    Some(Interruption::Pause(_))
                ) {
                    break;
                }
            }
        }
    }
    Ok(result)
}
