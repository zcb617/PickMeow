use super::{
    archive::{self, ScheduledRun},
    bilibili, browser, collection, short_post, youtube,
};
use crate::models::{
    browser::Settings,
    schedule::{CollectionKind, CollectionSettings, Plan, PostIntervalUnit, PostPlan, Schedule},
    ImportResult,
};
use crate::services::short_post::{short_post_service, ShortPostService};
use chrono::{DateTime, Local, NaiveDateTime, NaiveTime, TimeDelta, Timelike, Utc};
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

/// None means an old caller omitted the entire platform segment.
pub struct CookieChanges {
    pub youtube: Option<CookieChange>,
    pub bilibili: Option<CookieChange>,
}
impl From<CookieChange> for CookieChanges {
    fn from(change: CookieChange) -> Self {
        Self {
            youtube: Some(change),
            bilibili: None,
        }
    }
}
pub fn save_with_cookies(
    data: &Path,
    settings: Settings,
    plan: Plan,
    changes: impl Into<CookieChanges>,
) -> ImportResult<()> {
    save_platforms_at(data, settings, plan, changes.into(), Local::now)
}

pub fn configuration(data: &Path) -> ImportResult<CollectionSettings> {
    let (settings, schedule) = browser::configuration(data)?;
    Ok(CollectionSettings {
        settings,
        cookie_name: cookie_name(schedule.youtube_cookies.as_deref()),
        bilibili_cookie_name: cookie_name(schedule.bilibili_cookies.as_deref()),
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
    plan: Plan,
    includes_youtube: bool,
    cookies: CookieChange,
    now: impl FnOnce() -> DateTime<Local>,
) -> ImportResult<()> {
    save_platforms_at(
        data,
        settings,
        plan,
        CookieChanges {
            youtube: includes_youtube.then_some(cookies),
            bilibili: None,
        },
        now,
    )
}

fn save_platforms_at(
    data: &Path,
    settings: Settings,
    mut plan: Plan,
    changes: CookieChanges,
    now: impl FnOnce() -> DateTime<Local>,
) -> ImportResult<()> {
    let includes_youtube = changes.youtube.is_some();
    let includes_bilibili = changes.bilibili.is_some();
    let cookies = changes.youtube.unwrap_or(CookieChange::Keep);
    let bilibili_cookies = changes.bilibili.unwrap_or(CookieChange::Keep);
    browser::save_configuration(data, settings, |current| {
        validate_times(plan.enabled, &mut plan.times)?;
        if includes_youtube {
            validate_times(plan.youtube.enabled, &mut plan.youtube.times)
                .map_err(|err| format!("YouTube：{err}"))?;
        }
        if includes_bilibili {
            validate_times(plan.bilibili.enabled, &mut plan.bilibili.times)
                .map_err(|err| format!("B 站：{err}"))?;
        }
        post_interval_seconds(&plan.post)?;
        post_batch_size(&plan.post)?;
        browser::normalize_collection_scope(&mut plan.scope)?;
        if let CookieChange::Replace(path) = &cookies {
            browser::validate_cookies(path)?;
        }
        if let CookieChange::Replace(path) = &bilibili_cookies {
            browser::validate_cookies(path).map_err(|err| format!("B 站：{err}"))?;
        }
        match bilibili_cookies {
            CookieChange::Keep => (),
            CookieChange::Clear => current.bilibili_cookies = None,
            CookieChange::Replace(path) => current.bilibili_cookies = Some(path),
        }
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
        if includes_bilibili {
            current.plan.bilibili.times.sort();
            if current.plan.bilibili.enabled != plan.bilibili.enabled
                || current.plan.bilibili.times != plan.bilibili.times
            {
                current.bilibili_through = plan.bilibili.enabled.then(|| now.naive_local());
            }
        } else {
            plan.bilibili = std::mem::take(&mut current.plan.bilibili);
        }
        current.plan = plan;
        Ok(())
    })
}

/// 东京时间 00:00～06:00 对应 UTC 前一天 15:00～21:00，仅限制新自动任务。
pub(super) fn resting(at: DateTime<Utc>) -> bool {
    (15..21).contains(&at.hour())
}

// Only the latest local slot matters: each author has its own durable lower bound.
fn articles_due(
    schedule: &mut Schedule,
    now: DateTime<Local>,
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

fn youtube_due(
    schedule: &mut Schedule,
    now: DateTime<Local>,
) -> ImportResult<Option<NaiveDateTime>> {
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

fn bilibili_due(
    schedule: &mut Schedule,
    now: DateTime<Local>,
) -> ImportResult<Option<NaiveDateTime>> {
    if !schedule.plan.bilibili.enabled {
        return Ok(None);
    }
    latest_daily_slot(
        schedule.bilibili_through,
        now,
        schedule.plan.bilibili.enabled,
        &mut schedule.plan.bilibili.times,
    )
}

fn latest_daily_slot(
    through: Option<NaiveDateTime>,
    now: DateTime<Local>,
    enabled: bool,
    times: &mut [String],
) -> ImportResult<Option<NaiveDateTime>> {
    let through = through.ok_or("定时采集缺少起始时间，请关闭后重新启用")?;
    let times = validate_times(enabled, times)?;
    if resting(now.to_utc()) {
        return Ok(None);
    }
    let now = now.naive_local();
    let mut latest = None;
    for time in times {
        let day = if time <= now.time() {
            now.date()
        } else {
            now.date().pred_opt().ok_or("本机日期无效")?
        };
        latest = latest.max(Some(day.and_time(time)));
    }
    let Some(slot) = latest.filter(|at| *at > through) else {
        return Ok(None);
    };
    // 恢复时不能把凌晨的计划当作错过的任务补跑。
    let at = slot
        .and_local_timezone(Local)
        .earliest()
        .ok_or("本地计划时间无效")?;
    Ok((!resting(at.to_utc())).then_some(slot))
}

struct PostWindow {
    from: DateTime<Utc>,
    to: DateTime<Utc>,
}

fn post_due(schedule: &Schedule, now: DateTime<Utc>) -> ImportResult<Option<PostWindow>> {
    if resting(now) || !active(&schedule.plan, CollectionKind::Post) {
        return Ok(None);
    }
    let through = schedule
        .post_through
        .ok_or("短文定时采集缺少起始时间，请关闭后重新启用")?;
    let seconds = post_interval_seconds(&schedule.plan.post)?;
    let intervals = now.signed_duration_since(through).num_seconds() / seconds;
    // Advance from the previous boundary, not the time the worker woke up.
    if intervals <= 0 {
        return Ok(None);
    }
    let to = through + TimeDelta::seconds(intervals * seconds);
    Ok((!resting(to)).then_some(PostWindow { from: through, to }))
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
    if articles_due(&mut schedule, clock())?.is_none() {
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
        let Some(slot) = articles_due(current, clock())? else {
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
    if youtube_due(&mut browser::configuration(data)?.1, clock())?.is_none() {
        return Ok(None);
    }
    let Some(lease) = youtube::try_lease(data)? else {
        return Ok(None);
    };
    let mut claimed = None;
    let saved = browser::update_schedule(data, |_, current| {
        let now = clock();
        let Some(slot) = youtube_due(current, now)? else {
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

/// B 站 uses its own data-directory lease and a daily plan independent of X.
pub async fn tick_bilibili(data: &Path, batch: &archive::Batch) -> ImportResult<()> {
    if let Some(task) = claim_bilibili(data, Local::now)? {
        collection::run(
            data,
            None,
            batch,
            collection::Job::ScheduledBilibili(task),
            |_| true,
        )
        .await?;
    }
    Ok(())
}

fn claim_bilibili(
    data: &Path,
    clock: impl Fn() -> DateTime<Local>,
) -> ImportResult<Option<bilibili::Prepared>> {
    if bilibili_due(&mut browser::configuration(data)?.1, clock())?.is_none() {
        return Ok(None);
    }
    let Some(lease) = bilibili::try_lease(data)? else {
        return Ok(None);
    };
    let mut claimed = None;
    let saved = browser::update_schedule(data, |_, current| {
        let now = clock();
        let Some(slot) = bilibili_due(current, now)? else {
            return Ok(false);
        };
        let slot_ms = slot
            .and_local_timezone(Local)
            .earliest()
            .ok_or("本地 B 站 计划时间无效")?
            .timestamp_millis();
        claimed = bilibili::prepare_scheduled(data, lease, now.timestamp_millis(), slot_ms)?;
        current.bilibili_through = Some(slot);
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
mod bilibili_tests;
#[cfg(test)]
mod tests;
