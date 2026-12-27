use super::{
    article_end, close_article_tab, read, video, wait_for_exit, within_article, ArticleWorkspace,
    Capture, Duration, ImportResult, Instant, Media, Path, Settings, Tab, EXITING,
};
use crate::models::archive::{Article, MediaGap, MediaSlot, RepairProgress};

pub(super) const REPAIR_TIME: Duration = Duration::from_secs(600);

// Never transfer a new media URL onto a changed article just by ordinal.
fn verify(old: &Article, live: &Capture) -> ImportResult<()> {
    let published = chrono::DateTime::parse_from_rfc3339(&live.published)?.timestamp_millis();
    if old.url != live.url
        || old.published_ms != Some(published)
        || old.title != live.title
        || old.blocks.len() != live.blocks.len()
        || old.blocks.iter().zip(&live.blocks).any(|(a, b)| {
            a.kind != b.kind
                || a.text != b.text
                || (a.kind == "image"
                    && a.url.as_ref().is_some_and(|url| {
                        b.url
                            .as_deref()
                            .filter(|u| !u.is_empty())
                            .is_some_and(|fresh| fresh.split('?').next() != url.split('?').next())
                    }))
        })
    {
        return Err("原帖或图文顺序已变化，为避免错配已保留本地内容，请重新同步原帖".into());
    }
    Ok(())
}

async fn fill(
    tab: &mut Tab,
    old: &Article,
    gaps: &mut [MediaGap],
    workspace: &ArticleWorkspace<'_>,
    article_end: Instant,
    progress: &mut impl FnMut(RepairProgress),
) -> ImportResult<bool> {
    let live = if gaps
        .iter()
        .any(|g| !matches!(g.slot, MediaSlot::Image(_)) || g.source.is_none())
    {
        progress(RepairProgress::Verifying);
        let item = read(tab, old.handle.trim_start_matches('@'), &old.url).await?;
        verify(old, &item)?;
        Some(item)
    } else {
        // No article navigation or timeline request for known image URLs.
        tab.navigate("data:text/html,<title>Media</title>").await?;
        None
    };
    let mut media = Media {
        tab,
        data: workspace.data,
        folder: workspace.folder,
        article_end,
        video_max_bytes: workspace.video_max_bytes,
        blocked: false,
        video_setup_failed: false,
        reason: String::new(),
    };
    let total = gaps.len();
    let mut failed = 0;
    for (done, gap) in gaps.iter_mut().enumerate() {
        progress(RepairProgress::Downloading {
            done,
            total,
            failed,
            item: gap.stem.clone(),
        });
        let video = matches!(gap.slot, MediaSlot::Video(_));
        if let Some(item) = &live {
            match gap.slot {
                MediaSlot::Cover => gap.source.clone_from(&item.cover),
                MediaSlot::Avatar => gap.source.clone_from(&item.avatar),
                MediaSlot::Image(i) | MediaSlot::Video(i) if video || gap.source.is_none() => {
                    gap.source.clone_from(&item.blocks[i].url)
                }
                _ => (),
            }
        }
        gap.saved = media
            .download(gap.source.as_deref().unwrap_or_default(), &gap.stem, video)
            .await?;
        if video {
            gap.source = gap.source.as_deref().and_then(video::archive_url);
        }
        if gap.saved.is_none() {
            failed += 1;
            gap.reason.clone_from(&media.reason);
        }
    }
    Ok(media.blocked)
}

pub(crate) async fn repair(
    settings: Settings,
    port: Option<&Path>,
    old: &Article,
    gaps: &mut [MediaGap],
    workspace: ArticleWorkspace<'_>,
    progress: &mut impl FnMut(RepairProgress),
) -> ImportResult<bool> {
    let mut tab = Tab::open(settings, port)
        .await
        .map_err(|e| super::super::Interruption::Pause(e.to_string()))?;
    let end = article_end(REPAIR_TIME);
    let mut exiting = workspace.exiting.clone();
    let result = tokio::select! {
        biased;
        _ = wait_for_exit(&mut exiting) => Err(EXITING.into()),
        result = within_article(
            end,
            fill(&mut tab, old, gaps, &workspace, end, progress),
            || format!("补采媒体超时（超过 {} 秒），已有本地内容不变，请稍后重试", REPAIR_TIME.as_secs()),
        ) => result,
    };
    let closed = close_article_tab(tab, exiting).await;
    let restricted = result?;
    closed?;
    Ok(restricted)
}
