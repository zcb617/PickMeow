use super::{
    archive::{self, ScheduledRun},
    browser, collection, short_post,
};
use crate::models::{
    browser::Settings,
    schedule::{CollectionKind, CollectionSettings, Plan, PostIntervalUnit, PostPlan, Schedule},
    ImportResult,
};
use chrono::{DateTime, Local, NaiveDateTime, NaiveTime, TimeDelta, Utc};
use std::path::Path;

fn parse_time(value: &str) -> ImportResult<NaiveTime> {
    if let Ok(time) = NaiveTime::parse_from_str(value, "%H:%M") {
        if time.format("%H:%M").to_string() == value {
            return Ok(time);
        }
    }
    Err("请按 24 小时制填写完整时间（HH:mm）".into())
}

fn validate_times(plan: &mut Plan) -> ImportResult<Vec<NaiveTime>> {
    if plan.enabled && plan.times.is_empty() {
        return Err("启用定时采集需至少添加一个时间".into());
    }
    plan.times.sort();
    if plan.times.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err("执行时间不能重复".into());
    }
    plan.times.iter().map(|value| parse_time(value)).collect()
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

fn active(plan: &Plan, kind: CollectionKind) -> bool {
    plan.scope.contains(&kind)
        && match kind {
            CollectionKind::Articles => plan.enabled,
            CollectionKind::Post => plan.post.enabled,
        }
}

pub fn configuration(data: &Path) -> ImportResult<CollectionSettings> {
    let (settings, schedule) = browser::configuration(data)?;
    Ok(CollectionSettings {
        settings,
        plan: schedule.plan,
    })
}

pub fn save(data: &Path, settings: Settings, plan: Plan) -> ImportResult<()> {
    save_at(data, settings, plan, Local::now)
}

fn save_at(
    data: &Path,
    settings: Settings,
    mut plan: Plan,
    now: impl FnOnce() -> DateTime<Local>,
) -> ImportResult<()> {
    validate_times(&mut plan)?;
    post_interval_seconds(&plan.post)?;
    browser::normalize_collection_scope(&mut plan.scope)?;
    browser::save_configuration(data, settings, |current| {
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
    let through = schedule
        .through
        .ok_or("定时采集缺少起始时间，请关闭后重新启用")?;
    let mut latest = None;
    for time in validate_times(&mut schedule.plan)? {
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
            });
            Ok(true)
        })?;
        if let Some(run_at) = claimed {
            run(run_at)?;
        }
        Ok(())
    })?;
    Ok(())
}

/// One dedicated worker runs this to completion before checking the next interval.
/// The browser job lock and long-form pause/stop signals are deliberately not involved.
pub async fn tick_posts(data: &Path, batch: &archive::Batch) -> ImportResult<()> {
    let Some(task) = claim_posts(data, Utc::now)? else {
        return Ok(());
    };
    collection::run(
        data,
        None,
        batch,
        collection::Job::ScheduledPosts(task),
        |_| true,
    )
    .await?;
    Ok(())
}

fn claim_posts(
    data: &Path,
    clock: impl Fn() -> DateTime<Utc>,
) -> ImportResult<Option<short_post::Prepared>> {
    if post_due(&browser::configuration(data)?.1, clock())?.is_none() {
        return Ok(None);
    }
    // Never recover or consume a due slot while any short-post task owns the lease.
    let Some(lease) = short_post::try_lease(data)? else {
        return Ok(None);
    };
    lease.recover(data)?;
    let mut claimed = None;
    let saved = browser::update_schedule(data, |_, current| {
        let Some(PostWindow { from, to: slot }) = post_due(current, clock())? else {
            return Ok(false);
        };
        // Freeze new authors' starting points before consuming the old boundary.
        claimed = short_post::prepare_scheduled(
            data,
            lease,
            from.timestamp_millis(),
            slot.timestamp_millis(),
        )?;
        current.post_through = Some(slot);
        Ok(true)
    });
    if let Err(error) = saved {
        // A failed file replacement after a successful DB commit must not leave
        // a permanently running task. The persisted author bounds are still valid.
        if let Some(task) = claimed {
            task.abandon(data)?;
        }
        return Err(error);
    }
    Ok(claimed)
}

#[cfg(test)]
mod tests;
