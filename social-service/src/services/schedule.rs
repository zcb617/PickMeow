use super::{
    archive::{self, ScheduledRun},
    browser, collection, short_post, youtube,
};
use crate::models::{
    browser::Settings,
    schedule::{CollectionKind, CollectionSettings, Plan, PostIntervalUnit, PostPlan, Schedule},
    ImportResult,
};
use crate::services::short_post::{short_post_service, ShortPostService};
use chrono::{DateTime, Local, NaiveDateTime, NaiveTime, TimeDelta, Utc};
use std::{num::NonZeroU32, path::Path};

fn parse_time(value: &str) -> ImportResult<NaiveTime> {
    if let Ok(time) = NaiveTime::parse_from_str(value, "%H:%M") {
        if time.format("%H:%M").to_string() == value {
            return Ok(time);
        }
    }
    Err("请按 24 小时制填写完整时间（HH:mm）".into())
}

fn validate_times(enabled: bool, times: &mut [String]) -> ImportResult<Vec<NaiveTime>> {
    if enabled && times.is_empty() {
        return Err("启用定时采集需至少添加一个时间".into());
    }
    times.sort();
    if times.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err("执行时间不能重复".into());
    }
    times.iter().map(|value| parse_time(value)).collect()
}

fn post_interval_seconds(plan: &PostPlan) -> ImportResult<i64> {
    if plan.interval == 0 {
        return Err("短文定时间隔必须为正整数".into());
    }
    let seconds = match plan.unit {
        PostIntervalUnit::Minutes => 60,
        PostIntervalUnit::Hours => 3600,
    };
    Ok(i64::from(plan.interval) * seconds)
}

fn post_batch_size(plan: &PostPlan) -> ImportResult<NonZeroU32> {
    NonZeroU32::new(plan.batch_size).ok_or_else(|| "短文每次采集人数必须为正整数".into())
}

pub(super) fn active(plan: &Plan, kind: CollectionKind) -> bool {
    plan.scope.contains(&kind)
        && match kind {
            CollectionKind::Articles => plan.enabled,
            CollectionKind::Post => plan.post.enabled,
        }
}

fn cookie_name(path: Option<&Path>) -> Option<String> {
    path?
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

pub enum CookieChange {
    Keep,
    Clear,
    Replace(std::path::PathBuf),
}

pub fn save_with_cookies(
    data: &Path,
    settings: Settings,
    plan: Plan,
    change: CookieChange,
) -> ImportResult<()> {
    save_configuration_at(data, settings, plan, true, change, Local::now)
}

pub fn configuration(data: &Path) -> ImportResult<CollectionSettings> {
    let (settings, schedule) = browser::configuration(data)?;
    Ok(CollectionSettings {
        settings,
        cookie_name: cookie_name(schedule.youtube_cookies.as_deref()),
        plan: schedule.plan,
    })
}

pub fn save(data: &Path, settings: Settings, plan: Plan) -> ImportResult<()> {
    save_at(data, settings, plan, Local::now)
}

/// Older clients omit the YouTube segment; preserve the plan read under the lock.
pub fn save_legacy(data: &Path, settings: Settings, plan: Plan) -> ImportResult<()> {
    save_configuration_at(data, settings, plan, false, CookieChange::Keep, Local::now)
}

fn save_at(
    data: &Path,
    settings: Settings,
    plan: Plan,
    now: impl FnOnce() -> DateTime<Local>,
) -> ImportResult<()> {
    save_configuration_at(data, settings, plan, true, CookieChange::Keep, now)
}

fn save_configuration_at(
    data: &Path,
    settings: Settings,
    mut plan: Plan,
    includes_youtube: bool,
    cookies: CookieChange,
    now: impl FnOnce() -> DateTime<Local>,
) -> ImportResult<()> {
    validate_times(plan.enabled, &mut plan.times)?;
    if includes_youtube {
        validate_times(plan.youtube.enabled, &mut plan.youtube.times)
            .map_err(|err| format!("YouTube：{err}"))?;
    }
    post_interval_seconds(&plan.post)?;
    post_batch_size(&plan.post)?;
    browser::normalize_collection_scope(&mut plan.scope)?;
    if let CookieChange::Replace(path) = &cookies {
        browser::validate_youtube_cookies(path)?;
    }
    browser::save_configuration(data, settings, |current| {
        match cookies {
            CookieChange::Keep => (),
            CookieChange::Clear => current.youtube_cookies = None,
            CookieChange::Replace(path) => current.youtube_cookies = Some(path),
        }
        let now = now();
        let articles_active = active(&plan, CollectionKind::Articles);
        let post_active = active(&plan, CollectionKind::Post);
        current.plan.times.sort();
        if current.plan.enabled != plan.enabled
            || current.plan.times != plan.times
            || (articles_active && !active(&current.plan, CollectionKind::Articles))
        {
            current.through = articles_active.then(|| now.naive_local());
        }
        // Interval edits keep the previous boundary so the pending window is not lost.
        if current.plan.post.enabled != plan.post.enabled
            || (post_active && !active(&current.plan, CollectionKind::Post))
        {
            current.post_through = post_active.then(|| now.to_utc());
        }
        if includes_youtube {
            current.plan.youtube.times.sort();
            if current.plan.youtube.enabled != plan.youtube.enabled
                || current.plan.youtube.times != plan.youtube.times
            {
                current.youtube_through = plan.youtube.enabled.then(|| now.naive_local());
            }
        } else {
            plan.youtube = std::mem::take(&mut current.plan.youtube);
        }
        current.plan = plan;
    })
}

// Only the latest local slot matters: each author has its own durable lower bound.
fn articles_due(
    schedule: &mut Schedule,
    now: NaiveDateTime,
) -> ImportResult<Option<NaiveDateTime>> {
    if !active(&schedule.plan, CollectionKind::Articles) {
        return Ok(None);
    }
    latest_daily_slot(
        schedule.through,
        now,
        schedule.plan.enabled,
        &mut schedule.plan.times,
    )
}

fn youtube_due(schedule: &mut Schedule, now: NaiveDateTime) -> ImportResult<Option<NaiveDateTime>> {
    if !schedule.plan.youtube.enabled {
        return Ok(None);
    }
    latest_daily_slot(
        schedule.youtube_through,
        now,
        schedule.plan.youtube.enabled,
        &mut schedule.plan.youtube.times,
    )
}

fn latest_daily_slot(
    through: Option<NaiveDateTime>,
    now: NaiveDateTime,
    enabled: bool,
    times: &mut [String],
) -> ImportResult<Option<NaiveDateTime>> {
    let through = through.ok_or("定时采集缺少起始时间，请关闭后重新启用")?;
    let mut latest = None;
    for time in validate_times(enabled, times)? {
        let day = if time <= now.time() {
            now.date()
        } else {
            now.date().pred_opt().ok_or("本机日期无效")?
        };
        latest = latest.max(Some(day.and_time(time)));
    }
    Ok(latest.filter(|at| *at > through))
}

struct PostWindow {
    from: DateTime<Utc>,
    to: DateTime<Utc>,
}

fn post_due(schedule: &Schedule, now: DateTime<Utc>) -> ImportResult<Option<PostWindow>> {
    if !active(&schedule.plan, CollectionKind::Post) {
        return Ok(None);
    }
    let through = schedule
        .post_through
        .ok_or("短文定时采集缺少起始时间，请关闭后重新启用")?;
    let seconds = post_interval_seconds(&schedule.plan.post)?;
    let intervals = now.signed_duration_since(through).num_seconds() / seconds;
    // Advance from the previous boundary, not the time the worker woke up.
    Ok((intervals > 0).then(|| PostWindow {
        from: through,
        to: through + TimeDelta::seconds(intervals * seconds),
    }))
}

/// Claim only a due article slot, saving it before releasing the configuration lock.
pub fn tick_articles(
    data: &Path,
    run: impl FnOnce(ScheduledRun) -> ImportResult<()>,
) -> ImportResult<()> {
    articles_at(data, Local::now, run)
}

fn articles_at(
    data: &Path,
    clock: impl Fn() -> DateTime<Local>,
    run: impl FnOnce(ScheduledRun) -> ImportResult<()>,
) -> ImportResult<()> {
    let (_, mut schedule) = browser::configuration(data)?;
    if articles_due(&mut schedule, clock().naive_local())?.is_none() {
        return Ok(());
    }
    archive::try_job(|| {
        if let Some(run_at) = claim_articles(data, clock)? {
            run(run_at)?;
        }
        Ok(())
    })?;
    Ok(())
}

fn claim_articles(
    data: &Path,
    clock: impl FnOnce() -> DateTime<Local>,
) -> ImportResult<Option<ScheduledRun>> {
    let mut claimed = None;
    browser::update_schedule(data, |settings, current| {
        let Some(slot) = articles_due(current, clock().naive_local())? else {
            return Ok(false);
        };
        current.through = Some(slot);
        claimed = Some(ScheduledRun {
            settings: settings.clone(),
            slot: slot
                .and_local_timezone(Local)
                .earliest()
                .ok_or("本地计划时间无效")?
                .timestamp_millis(),
            latest_slot: |data| Ok(claim_articles(data, Local::now)?.map(|run| run.slot)),
        });
        Ok(true)
    })?;
    Ok(claimed)
}

/// The short-post worker executes one batch at a time, without long-form controls.
pub async fn tick_posts(
    data: &Path,
    port: Option<&Path>,
    batch: &archive::Batch,
) -> ImportResult<()> {
    posts_at(data, port, batch, Utc::now).await
}

async fn posts_at(
    data: &Path,
    port: Option<&Path>,
    batch: &archive::Batch,
    clock: impl Fn() -> DateTime<Utc>,
) -> ImportResult<()> {
    let (settings, schedule) = browser::configuration(data)?;
    if post_due(&schedule, clock())?.is_none() {
        return Ok(());
    }
    let Some(lease) = short_post::try_lease(data)? else {
        return Ok(());
    };
    lease.recover(data)?;
    let collector = schedule.plan.post.collector;
    collection::scheduled_posts(
        data,
        port,
        batch,
        short_post::PostSourceConfig {
            collector,
            settings,
        },
        || {
            // Claim the newest trigger only once execution can start. Until then the
            // previous cursor and the lower bound of a new author's window stay intact.
            Ok(claim_posts_with_lease(data, lease, clock)?.map(|(task, _)| task))
        },
    )
    .await
}

/// YouTube uses its own data-directory lease and a daily plan independent of X.
pub async fn tick_youtube(data: &Path, batch: &archive::Batch) -> ImportResult<()> {
    if let Some(task) = claim_youtube(data, Local::now)? {
        collection::run(
            data,
            None,
            batch,
            collection::Job::ScheduledYoutube(task),
            |_| true,
        )
        .await?;
    }
    Ok(())
}

fn claim_youtube(
    data: &Path,
    clock: impl Fn() -> DateTime<Local>,
) -> ImportResult<Option<youtube::Prepared>> {
    if youtube_due(&mut browser::configuration(data)?.1, clock().naive_local())?.is_none() {
        return Ok(None);
    }
    let Some(lease) = youtube::try_lease(data)? else {
        return Ok(None);
    };
    let mut claimed = None;
    let saved = browser::update_schedule(data, |_, current| {
        let now = clock();
        let Some(slot) = youtube_due(current, now.naive_local())? else {
            return Ok(false);
        };
        let slot_ms = slot
            .and_local_timezone(Local)
            .earliest()
            .ok_or("本地 YouTube 计划时间无效")?
            .timestamp_millis();
        claimed = youtube::prepare_scheduled(data, lease, now.timestamp_millis(), slot_ms)?;
        current.youtube_through = Some(slot);
        Ok(true)
    });
    if let Err(error) = saved {
        if let Some(task) = claimed {
            task.abandon(data)?;
        }
        return Err(error);
    }
    Ok(claimed)
}

#[cfg(test)]
fn claim_posts(
    data: &Path,
    clock: impl Fn() -> DateTime<Utc>,
) -> ImportResult<Option<(short_post::Prepared, short_post::PostSourceConfig)>> {
    if post_due(&browser::configuration(data)?.1, clock())?.is_none() {
        return Ok(None);
    }
    // Never recover or consume a due slot while any short-post task owns the lease.
    let Some(lease) = short_post::try_lease(data)? else {
        return Ok(None);
    };
    lease.recover(data)?;
    claim_posts_with_lease(data, lease, clock)
}

fn claim_posts_with_lease(
    data: &Path,
    lease: short_post::Lease,
    clock: impl FnOnce() -> DateTime<Utc>,
) -> ImportResult<Option<(short_post::Prepared, short_post::PostSourceConfig)>> {
    let mut claimed = None;
    let saved = browser::update_schedule(data, |settings, current| {
        let Some(PostWindow { from, to: slot }) = post_due(current, clock())? else {
            return Ok(false);
        };
        // Freeze new authors' starting points before consuming the old boundary.
        claimed = short_post_service()
            .prepare_scheduled(
                data,
                lease,
                from.timestamp_millis(),
                slot.timestamp_millis(),
                post_batch_size(&current.plan.post)?,
            )?
            .map(|task| {
                (
                    task,
                    short_post::PostSourceConfig {
                        collector: current.plan.post.collector,
                        settings: settings.clone(),
                    },
                )
            });
        current.post_through = Some(slot);
        Ok(true)
    });
    if let Err(error) = saved {
        // A failed file replacement after a successful DB commit must not leave
        // a permanently running task. The persisted author bounds are still valid.
        if let Some((task, _)) = claimed {
            task.abandon(data)?;
        }
        return Err(error);
    }
    Ok(claimed)
}

#[cfg(test)]
mod tests;
