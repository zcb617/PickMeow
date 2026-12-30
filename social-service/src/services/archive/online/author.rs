use super::{browser, collect_one, require_collectable, x, ImportResult};
use crate::{
    models::{
        archive::{AuthorItemKind, AuthorProgress, AuthorReport, AuthorReportItem, Interruption},
        browser::Settings,
        collection::Progress,
    },
    repositories::archive::sync,
};
use std::{
    ops::RangeInclusive,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::SystemTime,
};

static STOP_AUTHOR: AtomicBool = AtomicBool::new(false);

pub fn stop_author() {
    STOP_AUTHOR.store(true, Ordering::Relaxed);
}

const HISTORY_MS: i64 = 90 * 24 * 60 * 60 * 1000;

// Anchor the *first* lower bound before starting network I/O. A retry tomorrow
// must not lose yesterday's oldest day. Completed article IDs are the work log.
fn lower_bound(data: &Path, account_id: i64, now: i64) -> ImportResult<i64> {
    let from = sync::anchor(data, account_id, now - HISTORY_MS, now)?;
    if from > now {
        return Err("任务启动时间早于上次成功时间，请检查系统时钟".into());
    }
    Ok(from)
}

fn finish(data: &Path, account_id: i64, report: &AuthorReport) -> ImportResult<()> {
    let complete = report.incomplete.is_none()
        && report.added + report.existing + report.skipped == report.found;
    sync::finish(
        data,
        account_id,
        complete.then_some(report.to),
        report.incomplete.as_deref(),
    )
}

pub(super) fn now_ms() -> ImportResult<i64> {
    Ok(SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_millis() as i64)
}

pub async fn sync_author(
    data: &Path,
    port_file: Option<&Path>,
    handle: &str,
    window: RangeInclusive<i64>,
    progress: impl Fn(Progress) -> bool,
) -> ImportResult<AuthorReport> {
    use super::history::manual;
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
            &mut super::Shots::default(),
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

pub(super) async fn sync_at(
    data: &Path,
    port_file: Option<&Path>,
    handle: &str,
    batch: Option<(&Settings, i64, Option<crate::models::metrics::Schedule>)>,
    manual_window: Option<RangeInclusive<i64>>,
    shots: &mut super::Shots,
    progress: impl Fn(AuthorProgress) -> bool,
) -> ImportResult<AuthorReport> {
    let account = require_collectable(data, handle)?;
    let handle = account.profile.handle;
    let settings = match batch {
        Some((settings, _, _)) => settings.clone(),
        None => browser::load(data)?,
    };
    let tracked = manual_window.is_none();
    let (from, to) = match manual_window {
        Some(window) => window.into_inner(),
        None => {
            let to = match batch {
                Some((_, to, _)) => to,
                None => now_ms()?,
            };
            (lower_bound(data, account.id, to)?, to)
        }
    };
    let scan = match x::column::discover(
        settings.clone(),
        port_file,
        &handle,
        from,
        to,
        |found| {
            progress(AuthorProgress {
                phase: "scan",
                found,
                done: 0,
            })
        },
        |image, label| shots.save(data, &handle, None, image, label),
    )
    .await
    {
        Ok(scan) => scan,
        Err(e) => {
            if tracked {
                sync::finish(data, account.id, None, Some(&e.to_string()))?;
            }
            return Err(e);
        }
    };
    let mut report = AuthorReport {
        from,
        to,
        oldest: scan.oldest,
        found: scan.candidates.len(),
        added: 0,
        existing: 0,
        skipped: 0,
        failed: 0,
        items: vec![],
        partial: 0,
        missing_items: Some(0),
        missing_media: vec![],
        first: None,
        incomplete: scan.incomplete,
        interruption: None,
    };
    let mut stopped = false;
    for (done, row) in scan.candidates.into_iter().enumerate() {
        if !progress(AuthorProgress {
            phase: "collect",
            found: report.found,
            done,
        }) {
            stopped = true;
            report.incomplete =
                Some("采集已暂停或终止，已入库的文章保留，继续采集时会跳过已有文章".into());
            break;
        }
        let url = x::post_url(&handle, &row.id);
        match collect_one(
            data,
            port_file,
            &url,
            Some((
                &settings,
                row.published,
                batch.and_then(|(_, _, plan)| plan),
            )),
            shots,
            |_| true,
        )
        .await
        {
            Ok((item, _)) if item.existing => report.existing += 1,
            Ok((item, title)) => {
                report.added += 1;
                if !item.missing.is_empty() {
                    report.items.push(AuthorReportItem {
                        id: row.id,
                        url,
                        title: Some(title),
                        kind: AuthorItemKind::MissingMedia,
                        reason: format!(
                            "入库时缺失 {} 项媒体（{}），可在任务中补采",
                            item.missing.len(),
                            item.missing[0]
                        ),
                    });
                    report
                        .missing_media
                        .push((item.id.clone(), item.missing.len()));
                    report.partial = report.missing_media.len();
                    *report.missing_items.get_or_insert(0) += item.missing.len();
                }
                report.first.get_or_insert(item.id);
                if item.restricted {
                    let reason = Interruption::Pause(
                        "X 暂时限制媒体下载，正文已保留，请稍后继续采集并补采媒体".into(),
                    );
                    report.incomplete = Some(reason.to_string());
                    report.interruption = Some(reason);
                    break;
                }
            }
            Err(e) => {
                if let Some(reason) = e.downcast_ref::<Interruption>() {
                    report.interruption = Some(reason.clone());
                    report.incomplete = Some(format!("帖子 {}：{e}", row.id));
                    break;
                }
                let kind = if e.is::<x::article::Paywall>() {
                    report.skipped += 1;
                    AuthorItemKind::Paywall
                } else {
                    report.failed += 1;
                    AuthorItemKind::Failed
                };
                report.items.push(AuthorReportItem {
                    id: row.id,
                    url,
                    title: None,
                    kind,
                    reason: e.to_string(),
                });
            }
        }
    }
    if !stopped
        && report.interruption.is_none()
        && !progress(AuthorProgress {
            phase: "collect",
            found: report.found,
            done: report.found,
        })
    {
        stopped = true;
        report.incomplete = Some("采集已暂停或终止，已入库的文章保留".into());
    }
    if !stopped && report.interruption.is_none() {
        if let Err(e) = require_collectable(data, &handle) {
            report.interruption = e.downcast_ref::<Interruption>().cloned();
            report.incomplete = Some(e.to_string());
        }
    }
    if !stopped && report.interruption.is_none() && report.failed > 0 {
        let mut message = report
            .incomplete
            .take()
            .map(|m| format!("{m}；"))
            .unwrap_or_default();
        message.push_str(&format!(
            "有 {} 篇文章采集失败，已入库的文章保留，请稍后重试",
            report.failed
        ));
        if report.failed == 1 {
            if let Some(item) = report
                .items
                .iter()
                .find(|i| i.kind == AuthorItemKind::Failed)
            {
                message.push_str(&format!("（帖子 {}：{}）", item.id, item.reason));
            }
        }
        report.incomplete = Some(message);
    }
    if tracked {
        finish(data, account.id, &report)?;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_keep_the_first_lower_bound_and_success_is_per_author() -> ImportResult<()> {
        let tmp = tempfile::tempdir()?;
        let now = HISTORY_MS + 999;

        use crate::services::account::follow;
        let author = follow(tmp.path(), "https://x.com/first", "", "")?;
        let other = follow(tmp.path(), "https://x.com/second", "", "")?;
        let from = lower_bound(tmp.path(), author, now)?;
        assert_eq!(from, 999);
        let mut report = AuthorReport {
            from,
            to: now,
            oldest: Some(10),
            found: 2,
            added: 1,
            existing: 0,
            skipped: 0,
            failed: 0,
            items: vec![],
            partial: 0,
            missing_items: Some(0),
            missing_media: vec![],
            first: None,
            incomplete: None,
            interruption: None,
        };
        finish(tmp.path(), author, &report)?;

        assert_eq!(lower_bound(tmp.path(), author, now + 5000)?, from);
        report.existing = 1;
        report.incomplete = Some("未触及下界".into());
        finish(tmp.path(), author, &report)?;
        assert_eq!(lower_bound(tmp.path(), author, now + 5000)?, from);
        report.incomplete = None;
        finish(tmp.path(), author, &report)?;
        assert_eq!(lower_bound(tmp.path(), author, now + 5000)?, now);
        assert_eq!(lower_bound(tmp.path(), other, now + 5000)?, from + 5000);
        assert!(lower_bound(tmp.path(), author, now - 1).is_err());
        Ok(())
    }
}
