use super::*;
use crate::services::archive::{article_service, ArticleService};
use crate::{
    models::{
        batch::{Event, Trigger},
        schedule::CollectionKind::{Articles, Post},
    },
    services::account,
};
use serde_json::json;
use std::{cell::Cell, fs, sync::mpsc, time::Duration};
use tauri::async_runtime::block_on;

#[test]
fn tokyo_rest_blocks_new_runs_and_skips_night_slots_without_moving_post_bounds() -> ImportResult<()>
{
    let midnight = at(19, 15, 0).and_utc();
    let resume = midnight + TimeDelta::hours(6);
    let before = midnight - TimeDelta::minutes(10);
    assert!(!resting(midnight - TimeDelta::milliseconds(1)));
    assert!(resting(midnight));
    assert!(resting(resume - TimeDelta::milliseconds(1)));
    assert!(!resting(resume));

    let schedule = Schedule {
        plan: Plan {
            post: post_plan(15, PostIntervalUnit::Minutes),
            ..Default::default()
        },
        post_through: Some(before),
        ..Default::default()
    };
    assert!(post_due(&schedule, resume - TimeDelta::minutes(1))?.is_none());
    assert!(post_due(&schedule, resume)?.is_none());
    let next = resume + TimeDelta::minutes(5);
    let window = post_due(&schedule, next)?.unwrap();
    assert_eq!((window.from, window.to), (before, next));

    let local_time = |t: DateTime<Utc>| t.with_timezone(&Local).format("%H:%M").to_string();
    let mut times = [local_time(midnight), local_time(next)];
    let through = Some(before.with_timezone(&Local).naive_local());
    for now in [midnight, resume, next] {
        let now = now.with_timezone(&Local);
        let slot = latest_daily_slot(through, now, true, &mut times)?;
        assert_eq!(slot, (now.to_utc() == next).then_some(now.naive_local()));
    }
    Ok(())
}

fn at(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
    chrono::NaiveDate::from_ymd_opt(2026, 12, day)
        .unwrap()
        .and_hms_opt(hour, minute, 0)
        .unwrap()
}

fn plan(times: &[&str]) -> Plan {
    Plan {
        enabled: true,
        times: times.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    }
}

fn local(at: NaiveDateTime) -> DateTime<Local> {
    at.and_local_timezone(Local).unwrap()
}

fn set_plan(data: &Path, plan: Plan, now: NaiveDateTime) -> ImportResult<()> {
    save_at(data, browser::load(data)?, plan, || local(now))
}

fn tick_articles_at(
    data: &Path,
    now: NaiveDateTime,
    mut run: impl FnMut(i64) -> ImportResult<()>,
) -> ImportResult<()> {
    articles_at(data, || local(now), |claim| run(claim.slot))
}

fn run_claim(
    data: &Path,
    (task, config): (short_post::Prepared, short_post::PostSourceConfig),
) -> ImportResult<()> {
    block_on(collection::scheduled_posts(
        data,
        None,
        &archive::Batch::default(),
        config,
        || Ok(Some(task)),
    ))
}

fn slots(data: &Path, now: NaiveDateTime) -> ImportResult<Vec<(CollectionKind, i64)>> {
    let mut slots = Vec::new();
    tick_articles_at(data, now, |at| {
        slots.push((Articles, at));
        Ok(())
    })?;
    if let Some(task) = claim_posts(data, || local(now).to_utc())? {
        let post_slot = browser::configuration(data)?.1.post_through.unwrap();
        slots.push((Post, post_slot.timestamp_millis()));
        // These clock-only tests use an empty roster, never a live source.
        run_claim(data, task)?;
    }
    Ok(slots)
}

fn slot(kind: CollectionKind, at: NaiveDateTime) -> (CollectionKind, i64) {
    (kind, local(at).timestamp_millis())
}

fn post_plan(interval: u32, unit: PostIntervalUnit) -> PostPlan {
    PostPlan {
        enabled: true,
        interval,
        unit,
        ..Default::default()
    }
}

#[test]
fn legacy_plan_defaults_and_uses_exact_wire_values() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    assert_eq!(configuration(data)?.plan, Plan::default());
    let old_plan = json!({"enabled":true,"times":["08:00"]});
    assert_eq!(
        serde_json::from_value::<Plan>(old_plan.clone())?,
        plan(&["08:00"])
    );
    let file = data.join("browser.json");
    fs::write(
        &file,
        r#"{"active":"local","localUrl":"http://127.0.0.1:9222","dockerUrl":"","schedule":{"enabled":true,"times":["08:00"],"through":"2026-12-19T07:00:00","post":{"enabled":false,"interval":1,"unit":"hours"}}}"#,
    )?;
    let config = configuration(data)?;
    assert_eq!(config.plan, plan(&["08:00"]));
    let encoded = serde_json::to_value(config)?;
    assert_eq!(encoded["plan"]["scope"], json!(["Articles", "post"]));
    assert_eq!(
        encoded["plan"]["post"],
        json!({"enabled":false,"interval":1,"unit":"hours","collector":"fxembed","batchSize":20})
    );
    assert_eq!(
        serde_json::to_value(post_plan(3, PostIntervalUnit::Minutes))?,
        json!({"enabled":true,"interval":3,"unit":"minutes","collector":"fxembed","batchSize":20})
    );
    assert!(encoded["plan"].get("through").is_none());
    assert!(encoded["plan"].get("post_through").is_none());

    for invalid in [
        json!(null),
        json!(["articles"]),
        json!(["Post"]),
        json!(["other"]),
    ] {
        let mut request = old_plan.clone();
        request["scope"] = invalid;
        assert!(serde_json::from_value::<Plan>(request).is_err());
    }
    for invalid in [
        json!(null),
        json!({"enabled":true,"interval":1,"unit":"seconds"}),
        json!({"enabled":true,"interval":1,"unit":"Hours"}),
        json!({"enabled":true,"interval":-1,"unit":"hours"}),
        json!({"enabled":true,"interval":1.5,"unit":"hours"}),
        json!({"enabled":true,"interval":4294967296_u64,"unit":"hours"}),
    ] {
        let mut request = old_plan.clone();
        request["post"] = invalid;
        assert!(serde_json::from_value::<Plan>(request).is_err());
    }
    Ok(())
}

#[test]
fn save_requires_nonempty_scope_and_normalizes_it_even_when_disabled() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let mut draft = Plan {
        scope: vec![Post, Articles, Articles, Post],
        ..Default::default()
    };
    set_plan(data, draft.clone(), at(19, 7, 0))?;
    assert_eq!(configuration(data)?.plan.scope, [Articles, Post]);
    let file = data.join("browser.json");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&fs::read(&file)?)?["schedule"]["scope"],
        json!(["Articles", "post"])
    );

    for kind in [Articles, Post] {
        draft.scope = vec![kind, kind];
        set_plan(data, draft.clone(), at(19, 7, 0))?;
        assert_eq!(configuration(data)?.plan.scope, [kind]);
    }
    let saved = fs::read(&file)?;
    draft.scope.clear();
    assert_eq!(
        set_plan(data, draft, at(19, 7, 0)).unwrap_err().to_string(),
        "请至少选择一种采集范围"
    );
    assert_eq!(fs::read(&file)?, saved);
    Ok(())
}

#[test]
fn validates_before_writing_and_keeps_previous_configuration() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    assert_eq!(configuration(data)?.plan, Plan::default());
    tick_articles_at(data, at(19, 12, 0), |_| panic!("disabled"))?;
    let file = data.join("browser.json");
    assert!(!file.exists());
    save(data, Settings::default(), plan(&["23:59", "00:00"]))?;
    assert_eq!(configuration(data)?.plan, plan(&["00:00", "23:59"]));
    let saved = fs::read(&file)?;
    let mut changed = Settings {
        local_url: "http://127.0.0.1:9512".into(),
        ..Default::default()
    };
    for times in [
        &[][..],
        &[""],
        &["8:00"],
        &["24:00"],
        &["09:60"],
        &["10:00:01"],
        &["12:30", "12:30"],
    ] {
        assert!(save(data, changed.clone(), plan(times)).is_err());
        assert_eq!(fs::read(&file)?, saved);
    }
    for enabled in [false, true] {
        let mut draft = plan(&["12:30"]);
        draft.post.enabled = enabled;
        draft.post.interval = 0;
        assert_eq!(
            save(data, changed.clone(), draft).unwrap_err().to_string(),
            "短文定时间隔必须为正整数"
        );
        assert_eq!(fs::read(&file)?, saved);
        let mut draft = plan(&["12:30"]);
        draft.post.enabled = enabled;
        draft.post.batch_size = 0;
        assert_eq!(
            save(data, changed.clone(), draft).unwrap_err().to_string(),
            "短文每次采集人数必须为正整数"
        );
        assert_eq!(fs::read(&file)?, saved);
    }
    changed.local_url = "http://example.com:9222".into();
    assert!(save(data, changed, plan(&["12:30"])).is_err());
    assert_eq!(fs::read(&file)?, saved);
    fs::write(&file, "{")?;
    assert!(tick_articles_at(data, at(20, 0, 0), |_| panic!("bad plan")).is_err());
    assert_eq!(fs::read(&file)?, b"{");
    Ok(())
}

#[test]
fn combined_save_preserves_legacy_settings_and_latest_claim() -> ImportResult<()> {
    let _serial = archive::JOB_TEST.lock().unwrap();
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let file = data.join("browser.json");
    fs::write(
        &file,
        r#"{"active":"docker","localUrl":"http://127.0.0.1:51837","dockerUrl":"http://127.0.0.1:19222"}"#,
    )?;
    assert_eq!(configuration(data)?.plan, Plan::default());
    let legacy = data.join("schedule.json");
    fs::write(
        &legacy,
        r#"{"enabled":true,"times":["08:00"],"through":"2026-12-19T07:00:00"}"#,
    )?;
    let mut draft = configuration(data)?;
    assert_eq!(
        draft.settings.active,
        crate::models::browser::Browser::Docker
    );
    assert_eq!(draft.plan, plan(&["08:00"]));
    tick_articles_at(data, at(19, 8, 0), |_| Ok(()))?;
    draft.plan.scope = vec![Post];
    draft.settings.local_url = "http://127.0.0.1:9512".into();
    save_at(data, draft.settings.clone(), draft.plan, || {
        local(at(19, 9, 0))
    })?;
    fs::write(legacy, "{")?;
    assert_eq!(browser::load(data)?, draft.settings);
    assert_eq!(browser::configuration(data)?.1.through, Some(at(19, 8, 0)));
    tick_articles_at(data, at(19, 9, 1), |_| panic!("duplicate slot"))?;
    let saved = fs::read(&file)?;
    fs::remove_file(data.join("schedule.lock"))?;
    fs::create_dir(data.join("schedule.lock"))?;
    assert!(save(data, Settings::default(), Plan::default()).is_err());
    assert_eq!(fs::read(&file)?, saved);
    Ok(())
}

#[test]
fn three_missed_times_coalesce_and_busy_or_repeated_ticks_do_not_lose_work() -> ImportResult<()> {
    let _serial = archive::JOB_TEST.lock().unwrap();
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let calls = Cell::new(0);
    let run = |slot| {
        let expected = if calls.get() == 0 {
            at(19, 13, 0)
        } else {
            at(20, 8, 0)
        };
        assert_eq!(
            slot,
            expected
                .and_local_timezone(Local)
                .unwrap()
                .timestamp_millis()
        );
        calls.set(calls.get() + 1);
        Ok(())
    };
    let times = plan(&["08:00", "13:00"]);
    set_plan(data, times.clone(), at(18, 9, 0))?;
    tick_articles_at(data, at(18, 12, 59), run)?;
    // A no-op save must not discard the outstanding 13:00, 08:00, 13:00 slots.
    set_plan(data, plan(&["13:00", "08:00"]), at(19, 14, 0))?;
    archive::with_job(|| tick_articles_at(data, at(19, 14, 0), run))?;
    assert_eq!(calls.get(), 0);
    tick_articles_at(data, at(20, 6, 1), run)?;
    assert_eq!(calls.get(), 1);
    assert_eq!(browser::configuration(data)?.1.through, Some(at(19, 13, 0)));
    tick_articles_at(data, at(20, 6, 1), run)?;
    tick_articles_at(data, at(19, 8, 1), run)?;
    tick_articles_at(data, at(20, 7, 59), run)?;
    assert_eq!(calls.get(), 1);
    tick_articles_at(data, at(20, 8, 0), run)?;
    assert_eq!(calls.get(), 2);
    assert!(tick_articles_at(data, at(20, 13, 0), |_| Err("启动失败".into())).is_err());
    tick_articles_at(data, at(20, 13, 1), run)?;
    assert_eq!(calls.get(), 2);
    Ok(())
}

#[test]
fn changing_other_scope_keeps_the_unclaimed_slot_with_unsorted_legacy_times() -> ImportResult<()> {
    let _serial = archive::JOB_TEST.lock().unwrap();
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    fs::write(
        data.join("schedule.json"),
        r#"{"enabled":true,"times":["20:00","08:00"],"through":"2026-12-19T07:00:00"}"#,
    )?;
    let mut draft = configuration(data)?;
    draft.plan.scope = vec![Articles];
    save_at(data, draft.settings, draft.plan, || local(at(19, 9, 0)))?;
    assert_eq!(browser::configuration(data)?.1.through, Some(at(19, 7, 0)));
    let reached = Cell::new(false);
    tick_articles_at(data, at(19, 9, 1), |slot| {
        assert_eq!(
            slot,
            at(19, 8, 0)
                .and_local_timezone(Local)
                .unwrap()
                .timestamp_millis()
        );
        reached.set(true);
        Ok(())
    })?;
    assert!(reached.get());
    assert_eq!(browser::configuration(data)?.1.through, Some(at(19, 8, 0)));
    Ok(())
}

#[test]
fn enabling_and_editing_are_not_retroactive_and_the_next_slot_is_inclusive() -> ImportResult<()> {
    let _serial = archive::JOB_TEST.lock().unwrap();
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let times = plan(&["08:00", "20:00"]);
    set_plan(data, times.clone(), at(20, 20, 0))?;
    let disabled = Plan {
        enabled: false,
        ..times.clone()
    };
    set_plan(data, disabled.clone(), at(20, 21, 0))?;
    assert_eq!(configuration(data)?.plan, disabled);
    tick_articles_at(data, at(22, 12, 0), |_| panic!("disabled"))?;
    set_plan(data, times, at(22, 12, 0))?;
    tick_articles_at(data, at(22, 12, 0), |_| panic!("re-enabled"))?;
    set_plan(data, plan(&["06:00", "13:00"]), at(22, 14, 0))?;
    tick_articles_at(data, at(22, 14, 0), |_| panic!("edited"))?;
    tick_articles_at(data, at(23, 6, 0), |_| Ok(()))?;
    assert_eq!(browser::configuration(data)?.1.through, Some(at(23, 6, 0)));
    Ok(())
}

#[test]
fn post_intervals_coalesce_from_persisted_boundaries_without_drift() -> ImportResult<()> {
    let _serial = archive::JOB_TEST.lock().unwrap();
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let mut draft = Plan {
        post: post_plan(2, PostIntervalUnit::Minutes),
        ..Default::default()
    };
    let start = at(19, 7, 0) + TimeDelta::milliseconds(456);
    let elapsed = |minutes| start + TimeDelta::minutes(minutes);
    set_plan(data, draft.clone(), start)?;
    assert!(slots(data, elapsed(2) - TimeDelta::milliseconds(1))?.is_empty());
    assert_eq!(slots(data, elapsed(2))?, [slot(Post, elapsed(2))]);
    assert_eq!(slots(data, elapsed(11))?, [slot(Post, elapsed(10))]);
    assert_eq!(
        browser::configuration(data)?.1.post_through,
        Some(local(elapsed(10)).to_utc())
    );
    assert!(slots(data, elapsed(11))?.is_empty());
    assert!(slots(data, elapsed(8))?.is_empty()); // Clock moved back.
    assert!(slots(data, elapsed(12) - TimeDelta::milliseconds(1))?.is_empty());
    assert_eq!(slots(data, elapsed(12))?, [slot(Post, elapsed(12))]);

    draft.post = post_plan(u32::MAX, PostIntervalUnit::Hours);
    set_plan(data, draft, elapsed(13))?;
    assert!(slots(data, at(31, 0, 0))?.is_empty());
    Ok(())
}

#[test]
fn shortening_post_interval_keeps_the_first_window_and_runs_once_when_due() -> ImportResult<()> {
    let _serial = archive::JOB_TEST.lock().unwrap();
    let due = at(19, 11, 0);
    for saved in [at(19, 10, 30), due, at(19, 11, 1), at(19, 11, 30)] {
        let dir = tempfile::tempdir()?;
        let data = dir.path();
        let mut draft = Plan {
            post: post_plan(6, PostIntervalUnit::Hours),
            ..Default::default()
        };
        set_plan(data, draft.clone(), at(19, 8, 0))?;
        draft.post.interval = 3;
        set_plan(data, draft, saved)?;
        if saved < due {
            assert!(slots(data, at(19, 10, 59))?.is_empty());
        }
        let tick = saved.max(due);
        assert_eq!(slots(data, tick)?, [slot(Post, due)]);
        assert!(slots(data, tick)?.is_empty());
        assert_eq!(slots(data, at(19, 14, 0))?, [slot(Post, at(19, 14, 0))]);
    }
    Ok(())
}

#[test]
fn post_interval_and_unit_edits_keep_the_last_slot_but_reenabling_restarts() -> ImportResult<()> {
    let _serial = archive::JOB_TEST.lock().unwrap();
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let mut draft = plan(&["08:00"]);
    set_plan(data, draft.clone(), at(19, 7, 0))?;
    draft.post.enabled = true;
    set_plan(data, draft.clone(), at(19, 8, 30))?;
    assert_eq!(slots(data, at(19, 9, 29))?, [slot(Articles, at(19, 8, 0))]);
    assert_eq!(slots(data, at(19, 9, 30))?, [slot(Post, at(19, 9, 30))]);

    draft.post.interval = 2;
    set_plan(data, draft.clone(), at(19, 10, 15))?;
    assert!(slots(data, at(19, 11, 29))?.is_empty());
    assert_eq!(slots(data, at(19, 11, 30))?, [slot(Post, at(19, 11, 30))]);

    draft.post.unit = PostIntervalUnit::Minutes;
    set_plan(data, draft.clone(), at(19, 11, 31))?;
    assert!(slots(data, at(19, 11, 31))?.is_empty());
    draft.times = vec!["15:00".into()];
    set_plan(data, draft.clone(), at(19, 11, 32))?;
    assert_eq!(slots(data, at(19, 11, 32))?, [slot(Post, at(19, 11, 32))]);

    draft.post.enabled = false;
    set_plan(data, draft.clone(), at(19, 14, 19))?;
    assert_eq!(configuration(data)?.plan.post, draft.post);
    assert!(slots(data, at(19, 14, 25))?.is_empty());
    draft.post.enabled = true;
    set_plan(data, draft, at(19, 14, 25))?;
    assert!(slots(data, at(19, 14, 26))?.is_empty());
    assert_eq!(slots(data, at(19, 14, 27))?, [slot(Post, at(19, 14, 27))]);
    Ok(())
}

#[test]
fn each_scope_exclusion_suppresses_only_its_clock_and_reselection_does_not_backfill(
) -> ImportResult<()> {
    let _serial = archive::JOB_TEST.lock().unwrap();
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let mut draft = plan(&["08:00", "08:20"]);
    draft.post = post_plan(15, PostIntervalUnit::Minutes);
    set_plan(data, draft.clone(), at(19, 7, 50))?;

    draft.scope = vec![Post];
    set_plan(data, draft.clone(), at(19, 7, 55))?;
    assert_eq!(configuration(data)?.plan, draft);
    assert!(slots(data, at(19, 8, 3))?.is_empty());
    draft.scope = vec![Articles, Post];
    set_plan(data, draft.clone(), at(19, 8, 5))?;
    assert_eq!(slots(data, at(19, 8, 5))?, [slot(Post, at(19, 8, 5))]);

    draft.scope = vec![Articles];
    set_plan(data, draft.clone(), at(19, 8, 10))?;
    assert_eq!(configuration(data)?.plan, draft);
    assert_eq!(slots(data, at(19, 8, 20))?, [slot(Articles, at(19, 8, 20))]);
    draft.scope = vec![Articles, Post];
    set_plan(data, draft, at(19, 8, 25))?;
    assert!(slots(data, at(19, 8, 39))?.is_empty());
    assert_eq!(slots(data, at(19, 8, 40))?, [slot(Post, at(19, 8, 40))]);
    Ok(())
}

#[test]
fn invalid_article_clock_does_not_block_due_posts() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let mut draft = plan(&["08:00"]);
    draft.post = post_plan(10, PostIntervalUnit::Minutes);
    set_plan(data, draft, at(19, 7, 50))?;
    browser::update_schedule(data, |_, current| {
        current.through = None;
        Ok(true)
    })?;
    let now = at(19, 8, 0);
    let error = tick_articles_at(data, now, |_| panic!("invalid clock")).unwrap_err();
    assert!(error.to_string().contains("缺少起始时间"));
    assert!(claim_posts(data, || local(now).to_utc())?.is_some());
    Ok(())
}

#[test]
fn posts_can_start_during_article_work_and_articles_can_start_during_posts() -> ImportResult<()> {
    let _serial = archive::JOB_TEST.lock().unwrap();
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let mut draft = plan(&["08:00", "08:10"]);
    draft.post = post_plan(10, PostIntervalUnit::Minutes);
    let start = at(19, 7, 50);
    let now = at(19, 8, 0);
    set_plan(data, draft, start)?;
    account::follow(data, "https://x.com/one", "", "")?;
    // The article callback holds the actual job lock, as it would during a pause.
    let error = tick_articles_at(data, now, |_| {
        assert!(claim_posts(data, || local(now).to_utc())?.is_some());
        Err("长文启动失败".into())
    })
    .unwrap_err();
    assert_eq!(error.to_string(), "长文启动失败");
    assert!(claim_posts(data, || local(now).to_utc())?.is_none());
    let tasks = short_post_service().history(data, false)?;
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].from_ms, local(start).timestamp_millis());
    assert_eq!(tasks[0].to_ms, local(now).timestamp_millis());
    assert_eq!(
        short_post_service().details(data, tasks[0].id)?[0].handle,
        "one"
    );
    let started = Cell::new(false);
    tick_articles_at(data, at(19, 8, 10), |_| {
        started.set(true);
        Ok(())
    })?;
    assert!(started.get());
    // An interrupted first run still anchors the next request at activation.
    short_post_service().recover(data)?;
    assert!(claim_posts(data, || local(at(19, 8, 37)).to_utc())?.is_some());
    let latest = &short_post_service().history(data, false)?[0];
    assert_eq!(latest.to_ms, local(at(19, 8, 30)).timestamp_millis());
    assert_eq!(
        short_post_service().details(data, latest.id)?[0].from_ms,
        local(start).timestamp_millis()
    );
    Ok(())
}

#[test]
fn failed_post_finalization_cannot_leave_an_old_task_running_after_next_tick() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let draft = Plan {
        post: post_plan(10, PostIntervalUnit::Minutes),
        ..Default::default()
    };
    set_plan(data, draft, at(19, 7, 50))?;
    let db = crate::db::open(data)?;
    for (minute, blocked) in [(0, "NEW.status='success'"), (10, "1")] {
        let task = claim_posts(data, || local(at(19, 8, minute)).to_utc())?.unwrap();
        db.execute_batch(&format!(
            "CREATE TRIGGER fail_finish BEFORE UPDATE ON short_post_tasks
            WHEN {blocked} BEGIN SELECT RAISE(ABORT,'test failure'); END;"
        ))?;
        assert!(run_claim(data, task).is_err());
        db.execute_batch("DROP TRIGGER fail_finish;")?;
        if minute == 0 {
            assert_eq!(
                short_post_service().history(data, true)?[0].status,
                crate::models::batch::TaskStatus::Interrupted
            );
        }
    }
    let task = claim_posts(data, || local(at(19, 8, 20)).to_utc())?.unwrap();
    run_claim(data, task)?;
    let rows = short_post_service().history(data, false)?;
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].status, crate::models::batch::TaskStatus::Success);
    assert!(rows[1..]
        .iter()
        .all(|row| row.status == crate::models::batch::TaskStatus::Interrupted));
    Ok(())
}

#[test]
fn scheduled_xbrowser_keeps_the_claimed_settings_and_only_advances_after_full_coverage(
) -> ImportResult<()> {
    use crate::{
        models::{batch::TaskStatus, schedule::PostCollector},
        platforms::x::short_post::xbrowser_fixture as fixture,
    };
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let account_id = account::follow(data, "https://x.com/Target", "", "")?;
    let start = DateTime::parse_from_rfc3339("2026-12-29T10:00:00Z")?.to_utc();
    let first_tick = start + TimeDelta::minutes(1);
    let second_tick = first_tick + TimeDelta::minutes(1);
    let mut plan = Plan {
        post: post_plan(1, PostIntervalUnit::Minutes),
        ..Default::default()
    };
    plan.post.collector = PostCollector::XBrowser;
    let mut valid = fixture::post("101", "Target", 20);
    valid["legacy"]["is_quote_status"] = json!(true);
    valid["quoted_status_result"] = json!({});
    let mut invalid = valid.clone();
    invalid["legacy"]["full_text"] = json!(null);
    let (settings, server) = fixture::serve(
        "Target",
        fixture::Scenario::Pages(vec![fixture::page(
            vec![valid.clone(), invalid.clone()],
            true,
        )]),
    );
    save_at(data, settings, plan.clone(), || start.with_timezone(&Local))?;
    let claim = claim_posts(data, || first_tick)?.unwrap();
    assert_eq!(claim.1.collector, PostCollector::XBrowser);
    let mut fxembed = plan.clone();
    fxembed.post.collector = PostCollector::FxEmbed;
    save_at(data, Settings::default(), fxembed, || {
        first_tick.with_timezone(&Local)
    })?;
    assert_eq!(
        browser::configuration(data)?.1.post_through,
        Some(first_tick)
    );
    run_claim(data, claim)?;
    assert!(server.join().unwrap().closed);
    let failed = &short_post_service().history(data, true)?[0];
    assert_eq!((failed.status, failed.added), (TaskStatus::Failed, 1));
    let author = &short_post_service().details(data, failed.id)?[0];
    assert!(author.has_screenshot);
    assert_eq!(
        short_post_service().screenshot(data, failed.id, &author.handle)?,
        [0xff, 0xd8, 0xff]
    );
    let db = crate::db::open(data)?;
    let checkpoint = || {
        db.query_row(
            "SELECT through_ms FROM account_sync WHERE account_id=?1 AND content_type='post'",
            [account_id],
            |row| row.get::<_, Option<i64>>(0),
        )
    };
    assert!(checkpoint()?.is_none());
    assert_eq!(short_post_service().list_posts(data)?[0].post.text, "正文");

    // A retry may hit the same post but must neither overwrite its good payload with missing author text
    // nor advance the success checkpoint when the selected collector warns about coverage.
    let (settings, server) = fixture::serve(
        "Target",
        fixture::Scenario::Pages(vec![fixture::page(vec![invalid], true)]),
    );
    save_at(data, settings, plan.clone(), || {
        first_tick.with_timezone(&Local)
    })?;
    let claim = claim_posts(data, || second_tick)?.unwrap();
    run_claim(data, claim)?;
    assert!(server.join().unwrap().closed);
    assert_eq!(short_post_service().list_posts(data)?[0].post.text, "正文");
    assert!(checkpoint()?.is_none());
    let retry = &short_post_service().history(data, true)?[0];
    assert_eq!(
        short_post_service().details(data, retry.id)?[0].from_ms,
        start.timestamp_millis()
    );

    let mut direct = fixture::post("201", "Other", 10);
    direct["legacy"]["is_quote_status"] = json!(true);
    valid["quoted_status_result"]["result"] = direct;
    let (settings, server) = fixture::serve(
        "Target",
        fixture::Scenario::Pages(vec![fixture::page(vec![valid], true)]),
    );
    save_at(data, settings, plan, || second_tick.with_timezone(&Local))?;
    let last_tick = second_tick + TimeDelta::minutes(1);
    let claim = claim_posts(data, || last_tick)?.unwrap();
    run_claim(data, claim)?;
    assert!(server.join().unwrap().closed);
    assert_eq!(checkpoint()?, Some(last_tick.timestamp_millis()));
    let latest = &short_post_service().history(data, true)?[0];
    assert_eq!(latest.status, TaskStatus::Success);
    assert!(short_post_service().details(data, latest.id)?[0]
        .error
        .is_none());
    assert!(!short_post_service().details(data, latest.id)?[0].has_screenshot);
    let posts = short_post_service().list_posts(data)?;
    assert_eq!(posts.len(), 1);
    let direct = posts[0].post.quote.as_ref().unwrap();
    assert_eq!(direct.id, "201");
    assert!(direct.quote.is_none());
    Ok(())
}

#[tokio::test]
async fn scheduled_xbrowser_passes_the_local_chrome_port_file() -> ImportResult<()> {
    use crate::{
        models::{batch::TaskStatus, schedule::PostCollector},
        platforms::x::short_post::xbrowser_fixture as fixture,
    };
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    account::follow(data, "https://x.com/Target", "", "")?;
    let now = local(at(19, 10, 0));
    let mut post = fixture::post("101", "Target", 20);
    post["legacy"]["created_at"] = json!((now - TimeDelta::seconds(30))
        .format("%a %b %d %H:%M:%S %z %Y")
        .to_string());
    let port_file = data.join("DevToolsActivePort");
    let (settings, browser) = fixture::serve_local(
        "Target",
        fixture::Scenario::Pages(vec![fixture::page(vec![post], true)]),
        &port_file,
    );
    let mut plan = Plan {
        post: post_plan(1, PostIntervalUnit::Minutes),
        ..Default::default()
    };
    plan.post.collector = PostCollector::XBrowser;
    save_at(data, settings, plan, || now - TimeDelta::minutes(2))?;
    posts_at(data, Some(&port_file), &archive::Batch::default(), || {
        now.to_utc()
    })
    .await?;
    let task = &short_post_service().history(data, true)?[0];
    assert_eq!((task.status, task.added), (TaskStatus::Success, 1));
    assert!(browser.join().unwrap().closed);
    Ok(())
}

#[test]
fn waiting_scheduled_articles_use_only_the_latest_trigger_as_the_cutoff() -> ImportResult<()> {
    use crate::models::batch::Control;
    use std::sync::{Arc, Mutex};

    let _serial = archive::JOB_TEST.lock().unwrap();
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    account::follow(data, "https://x.com/one", "", "")?;
    let listener = archive::mock_browser(data)?;
    set_plan(data, plan(&["11:00", "11:15", "11:30"]), at(19, 10, 0))?;
    let settings = browser::load(data)?;
    let other = Mutex::new(block_on(browser::acquire(
        &settings,
        || true,
        || panic!("free"),
    ))?);
    let server = std::thread::spawn(move || {
        archive::serve_tab(
            &listener,
            "https://x.com/one/articles",
            json!({"rows":[],"unverified":0,"empty":true,"loading":false,"y":0}),
        );
    });
    let batch = Arc::new(archive::Batch::default());
    let control = Arc::downgrade(&batch);
    batch.watch(move |event| match event {
        Event::BrowserWaiting { waiting: true } => {
            article_service().control(&control.upgrade().unwrap(), Control::Pause)
        }
        Event::Paused { .. } => {
            drop(
                other
                    .lock()
                    .unwrap()
                    .take()
                    .expect("the initial wait must occur"),
            );
            article_service().control(&control.upgrade().unwrap(), Control::Continue);
        }
        _ => (),
    });
    articles_at(
        data,
        || local(at(19, 11, 0)),
        |mut run| {
            assert_eq!(run.slot, local(at(19, 11, 0)).timestamp_millis());
            run.latest_slot =
                |data| Ok(claim_articles(data, || local(at(19, 11, 40)))?.map(|next| next.slot));
            block_on(article_service().scheduled(&batch, data, None, run))
        },
    )?;
    server.join().unwrap();
    let records = article_service().history_list(data)?.records;
    let cutoff = local(at(19, 11, 30)).timestamp_millis();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].round.started, cutoff);
    let attempts = article_service().details(data, records[0].id)?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].report.as_ref().unwrap().to, cutoff);
    tick_articles_at(data, at(19, 11, 40), |_| {
        panic!("older triggers must not replay")
    })?;
    Ok(())
}

#[tokio::test]
async fn waiting_scheduled_browser_posts_claim_one_latest_window_and_keep_its_lower_bound(
) -> ImportResult<()> {
    use crate::{
        models::{batch::TaskStatus, schedule::PostCollector},
        platforms::x::short_post::xbrowser_fixture as fixture,
    };
    use std::sync::{
        atomic::{AtomicI64, Ordering},
        Arc, Mutex,
    };

    let dir = tempfile::tempdir()?;
    let data = dir.path();
    account::follow(data, "https://x.com/Target", "", "")?;
    let start = local(at(19, 10, 45)).to_utc();
    let due = local(at(19, 11, 0)).to_utc();
    let latest = local(at(19, 11, 30)).to_utc();
    let mut post = fixture::post("101", "Target", 20);
    post["legacy"]["created_at"] = json!((latest - TimeDelta::minutes(1))
        .format("%a %b %d %H:%M:%S %z %Y")
        .to_string());
    let (settings, server) = fixture::serve(
        "Target",
        fixture::Scenario::Pages(vec![fixture::page(vec![post], true)]),
    );
    let other = Mutex::new(browser::acquire(&settings, || true, || panic!("free")).await?);
    let mut plan = Plan {
        post: post_plan(15, PostIntervalUnit::Minutes),
        ..Default::default()
    };
    plan.post.collector = PostCollector::XBrowser;
    save_at(data, settings, plan, || start.with_timezone(&Local))?;
    let batch = archive::Batch::default();
    let now = Arc::new(AtomicI64::new(due.timestamp_millis()));
    let clock = now.clone();
    let path = dir.path().to_owned();
    batch.watch(move |event| {
        if matches!(event, Event::PostsBrowserWaiting { waiting: true }) {
            assert!(short_post_service()
                .history(&path, false)
                .unwrap()
                .is_empty());
            assert_eq!(
                browser::configuration(&path).unwrap().1.post_through,
                Some(start)
            );
            clock.store(
                (latest + TimeDelta::minutes(10)).timestamp_millis(),
                Ordering::Relaxed,
            );
            drop(
                other
                    .lock()
                    .unwrap()
                    .take()
                    .expect("only one wait notification"),
            );
        }
    });
    let elapsed = std::time::Instant::now();
    posts_at(data, None, &batch, || {
        DateTime::from_timestamp_millis(now.load(Ordering::Relaxed)).unwrap()
    })
    .await?;
    assert!(
        elapsed.elapsed() >= Duration::from_secs(30),
        "release must not wake the waiter early"
    );
    assert!(server.join().unwrap().closed);
    let history = short_post_service().history(data, false)?;
    assert_eq!(history.len(), 1);
    let task = &history[0];
    assert_eq!(
        (task.from_ms, task.to_ms, task.status, task.added),
        (
            start.timestamp_millis(),
            latest.timestamp_millis(),
            TaskStatus::Success,
            1
        )
    );
    assert_eq!(
        short_post_service().details(data, task.id)?[0].from_ms,
        start.timestamp_millis()
    );
    assert_eq!(browser::configuration(data)?.1.post_through, Some(latest));
    Ok(())
}

#[test]
fn post_scope_is_rechecked_before_claiming() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let mut draft = plan(&["08:00"]);
    draft.post = post_plan(10, PostIntervalUnit::Minutes);
    set_plan(data, draft.clone(), at(19, 7, 50))?;
    let first = Cell::new(true);
    let task = claim_posts(data, || {
        if first.replace(false) {
            let mut updated = draft.clone();
            updated.scope = vec![Articles];
            set_plan(data, updated, at(19, 8, 0)).unwrap();
        }
        local(at(19, 8, 0)).to_utc()
    })?;
    assert!(task.is_none());
    assert_eq!(
        browser::configuration(data)?.1.post_through,
        Some(local(at(19, 7, 50)).to_utc())
    );
    Ok(())
}

#[test]
fn short_post_progress_never_replaces_article_events_or_history() -> ImportResult<()> {
    let _serial = archive::JOB_TEST.lock().unwrap();
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    account::follow(data, "https://x.com/one", "", "")?;
    let listener = archive::mock_browser(data)?;
    let mut draft = plan(&["08:10", "08:20"]);
    draft.post = post_plan(5, PostIntervalUnit::Minutes);
    set_plan(data, draft, at(19, 8, 3))?;
    let batch = archive::Batch::default();
    let (send, events) = mpsc::channel();
    batch.watch(move |event| send.send(event).unwrap());
    let dispatch = |now| -> ImportResult<Vec<Vec<String>>> {
        articles_at(
            data,
            || local(now),
            |run| {
                block_on(async {
                    tokio::time::timeout(
                        Duration::from_secs(5),
                        article_service().scheduled(&batch, data, None, run),
                    )
                    .await?
                })
            },
        )?;
        let mut starts = Vec::new();
        let mut finished = 0;
        for event in events.try_iter() {
            match event {
                Event::Start {
                    trigger: Trigger::Scheduled,
                    handles,
                    ..
                } => starts.push(handles),
                Event::Finished { summary } => {
                    assert!(!summary.stopped && summary.failed == 0);
                    finished += 1;
                }
                _ => (),
            }
        }
        assert_eq!(finished, starts.len());
        Ok(starts)
    };
    assert!(dispatch(at(19, 8, 8))?.is_empty());
    assert!(article_service().history_list(data)?.records.is_empty());

    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            archive::serve_tab(
                &listener,
                "https://x.com/one/articles",
                json!({"rows":[],"unverified":0,"empty":true,"loading":false,"y":0}),
            );
        }
    });
    assert_eq!(dispatch(at(19, 8, 10))?, [vec!["one"]]);
    assert_eq!(dispatch(at(19, 8, 20))?, [vec!["one"]]);
    batch.posts_changed(None);
    assert!(matches!(
        events.try_recv(),
        Ok(Event::PostsChanged { error: None })
    ));
    server.join().unwrap();
    assert_eq!(article_service().history_list(data)?.records.len(), 2);
    let (send, replay) = mpsc::channel();
    batch.watch(move |event| send.send(event).unwrap());
    let replay: Vec<_> = replay.try_iter().collect();
    assert!(matches!(replay.first(), Some(Event::Start { handles, .. }) if handles == &["one"]));
    assert!(matches!(replay.last(), Some(Event::Finished { .. })));
    Ok(())
}

#[test]
fn scheduled_batch_size_applies_to_both_collectors_when_busy_slots_coalesce() -> ImportResult<()> {
    use crate::models::schedule::PostCollector;

    for collector in [PostCollector::FxEmbed, PostCollector::XBrowser] {
        let dir = tempfile::tempdir()?;
        let data = dir.path();
        for author in ["first", "second", "third"] {
            account::follow(data, &format!("https://x.com/{author}"), "", "")?;
        }
        let start = at(19, 7, 50);
        let at_first_slot = local(at(19, 8, 0)).to_utc();
        let at_later_slot = local(at(19, 8, 20)).to_utc();
        let idle = local(at(19, 8, 24)).to_utc();
        let mut post = post_plan(10, PostIntervalUnit::Minutes);
        post.collector = collector;
        let mut plan = Plan {
            post,
            ..Default::default()
        };
        set_plan(data, plan.clone(), start)?;
        let lease = short_post::try_lease(data)?.unwrap();
        assert!(claim_posts(data, || at_first_slot)?.is_none());
        plan.post.batch_size = 2;
        set_plan(data, plan, at(19, 8, 12))?;
        assert_eq!(
            browser::configuration(data)?.1.post_through,
            Some(local(start).to_utc())
        );
        assert!(claim_posts(data, || at_later_slot)?.is_none());
        assert!(short_post_service().history(data, false)?.is_empty());
        drop(lease);

        let (task, config) = claim_posts(data, || idle)?.unwrap();
        assert_eq!(config.collector, collector);
        let tasks = short_post_service().history(data, false)?;
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].to_ms, at_later_slot.timestamp_millis());
        let authors = short_post_service().details(data, tasks[0].id)?;
        assert_eq!(
            authors
                .iter()
                .map(|row| row.handle.as_str())
                .collect::<Vec<_>>(),
            ["first", "second"]
        );
        assert!(authors
            .iter()
            .all(|row| row.from_ms == local(start).timestamp_millis()));
        task.abandon(data)?;
        assert!(claim_posts(data, || idle)?.is_none());
    }
    Ok(())
}

#[test]
fn due_short_post_tick_does_not_recover_manual_task_or_consume_the_slot() -> ImportResult<()> {
    use crate::models::{batch::TaskStatus, short_post::TaskTrigger};
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    account::follow(data, "https://x.com/one", "", "")?;
    let plan = Plan {
        post: post_plan(10, PostIntervalUnit::Minutes),
        ..Default::default()
    };
    let start = at(19, 7, 50);
    let due = local(at(19, 8, 0)).to_utc();
    set_plan(data, plan, start)?;
    let due_ms = due.timestamp_millis();
    let manual = short_post_service().prepare_authors(
        data,
        short_post::manual_lease(data)?,
        Some(&["one".into()]),
        due_ms..=due_ms + 60_000,
    )?;
    assert!(claim_posts(data, || due)?.is_none());
    short_post_service().recover(data)?;
    let tasks = short_post_service().history(data, false)?;
    assert_eq!(
        (tasks.len(), tasks[0].status, tasks[0].trigger),
        (1, TaskStatus::Running, TaskTrigger::Manual)
    );
    assert_eq!(
        browser::configuration(data)?.1.post_through,
        Some(local(start).to_utc())
    );
    drop(manual);
    let scheduled = claim_posts(data, || due)?.unwrap();
    assert_eq!(browser::configuration(data)?.1.post_through, Some(due));
    let tasks = short_post_service().history(data, false)?;
    assert_eq!(
        (tasks[0].status, tasks[0].trigger),
        (TaskStatus::Running, TaskTrigger::Scheduled)
    );
    assert_eq!(
        (tasks[1].status, tasks[1].trigger),
        (TaskStatus::Interrupted, TaskTrigger::Manual)
    );
    assert_eq!(
        short_post_service().details(data, tasks[0].id)?[0].from_ms,
        local(start).timestamp_millis()
    );
    drop(scheduled);
    Ok(())
}

#[test]
fn youtube_plan_is_independent_of_x_and_legacy_saves_preserve_it() -> ImportResult<()> {
    use crate::models::schedule::YoutubePlan;

    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let mut draft = plan(&["08:00"]);
    draft.youtube = YoutubePlan {
        enabled: true,
        times: vec!["20:00".into(), "08:00".into()],
        po_token: false,
        use_gpu: false,
    };
    set_plan(data, draft.clone(), at(19, 7, 0))?;
    let (settings, saved) = browser::configuration(data)?;
    assert_eq!(saved.plan.youtube.times, ["08:00", "20:00"]);
    assert!(!saved.plan.youtube.po_token);
    assert_eq!(saved.youtube_through, Some(at(19, 7, 0)));

    let mut changed = plan(&["09:00"]);
    changed.youtube = YoutubePlan {
        enabled: true,
        times: vec!["08:00".into(), "08:00".into()],
        po_token: false,
        use_gpu: false,
    };
    let old_file = fs::read(data.join("browser.json"))?;
    assert!(set_plan(data, changed.clone(), at(19, 7, 5)).is_err());
    assert_eq!(fs::read(data.join("browser.json"))?, old_file);

    save_legacy(data, settings, changed)?;
    let (_, saved) = browser::configuration(data)?;
    assert_eq!(saved.plan.times, ["09:00"]);
    assert_eq!(saved.plan.youtube.times, ["08:00", "20:00"]);
    assert_eq!(saved.youtube_through, Some(at(19, 7, 0)));
    draft.times = saved.plan.times;
    draft.youtube.po_token = true;
    draft.youtube.use_gpu = true;
    set_plan(data, draft, at(19, 7, 10))?;
    let (_, saved_again) = browser::configuration(data)?;
    assert!(saved_again.plan.youtube.po_token);
    assert!(saved_again.plan.youtube.use_gpu);
    assert_eq!(saved_again.youtube_through, Some(at(19, 7, 0)));
    assert_eq!(saved_again.through, saved.through);
    Ok(())
}

#[test]
fn youtube_busy_does_not_claim_and_empty_roster_only_consumes_latest_slot() -> ImportResult<()> {
    use crate::models::schedule::YoutubePlan;

    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let mut draft = plan(&["08:00"]);
    draft.youtube = YoutubePlan {
        enabled: true,
        times: vec!["08:00".into(), "13:00".into()],
        po_token: false,
        use_gpu: false,
    };
    set_plan(data, draft, at(19, 7, 0))?;
    let lease = youtube::try_lease(data)?.unwrap();
    let clock = || local(at(22, 14, 0));
    assert!(claim_youtube(data, clock)?.is_none());
    assert_eq!(
        browser::configuration(data)?.1.youtube_through,
        Some(at(19, 7, 0))
    );
    drop(lease);

    assert!(claim_youtube(data, clock)?.is_none());
    let (_, saved) = browser::configuration(data)?;
    assert_eq!(saved.youtube_through, Some(at(22, 13, 0)));
    assert_eq!(saved.through, Some(at(19, 7, 0)));
    assert!(youtube::history(data)?.is_empty());
    assert!(claim_youtube(data, clock)?.is_none());
    Ok(())
}

#[test]
fn youtube_restart_marks_claimed_slot_interrupted_without_reclaiming_it() -> ImportResult<()> {
    use crate::models::{schedule::YoutubePlan, youtube::TaskStatus};

    let dir = tempfile::tempdir()?;
    let data = dir.path();
    account::follow_with_youtube(data, "https://youtube.com/@Demo", "", "", Some(true))?;
    let future = Local::now().date_naive() + chrono::Days::new(2);
    let at = |hour| future.and_hms_opt(hour, 30, 0).unwrap();
    let mut draft = plan(&[]);
    draft.enabled = false;
    draft.youtube = YoutubePlan {
        enabled: true,
        times: vec!["08:00".into(), "13:00".into()],
        po_token: false,
        use_gpu: false,
    };
    set_plan(data, draft, at(7))?;
    let task = claim_youtube(data, || local(at(8)))?.unwrap();
    let first = youtube::history(data)?.remove(0);
    assert_eq!(first.status, TaskStatus::Running);
    drop(task);
    youtube::recover(data)?;
    assert!(claim_youtube(data, || local(at(8)))?.is_none());
    let interrupted = youtube::history(data)?.remove(0);
    assert_eq!(interrupted.id, first.id);
    assert_eq!(interrupted.status, TaskStatus::Interrupted);
    assert_eq!(interrupted.ended_ms, None);
    assert_eq!(
        browser::configuration(data)?.1.youtube_through,
        Some(future.and_hms_opt(8, 0, 0).unwrap())
    );
    let next = claim_youtube(data, || local(at(13)))?.unwrap();
    let history = youtube::history(data)?;
    assert_eq!(history.len(), 2);
    assert_ne!(history[0].id, interrupted.id);
    assert_eq!(history[1], interrupted);
    next.abandon(data)?;
    Ok(())
}

#[test]
fn existing_save_paths_preserve_bilibili_plan_cursor_and_private_cookie_path() -> ImportResult<()> {
    use crate::models::schedule::BilibiliPlan;
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let (settings, _) = browser::configuration(data)?;
    let cookies = std::path::PathBuf::from("/private/synthetic-bilibili-cookies.txt");
    let cursor = at(19, 7, 0);
    let bilibili = BilibiliPlan {
        enabled: true,
        times: vec!["09:00".into()],
        use_gpu: true,
    };
    browser::save_configuration(data, settings.clone(), |current| {
        current.plan.bilibili = bilibili.clone();
        current.bilibili_through = Some(cursor);
        current.bilibili_cookies = Some(cookies.clone());
        Ok(())
    })?;
    for legacy in [false, true] {
        let mut draft = plan(&["08:00"]);
        draft.enabled = false;
        if legacy {
            save_legacy(data, settings.clone(), draft)?;
        } else {
            save(data, settings.clone(), draft)?;
        }
        let (_, saved) = browser::configuration(data)?;
        assert_eq!(saved.plan.bilibili, bilibili);
        assert_eq!(saved.bilibili_through, Some(cursor));
        assert_eq!(saved.bilibili_cookies, Some(cookies.clone()));
        let response = serde_json::to_value(configuration(data)?)?;
        assert_eq!(
            response["bilibiliCookieName"],
            "synthetic-bilibili-cookies.txt"
        );
        assert!(!response.to_string().contains("/private"));
    }
    Ok(())
}

#[test]
fn youtube_progress_notification_does_not_replace_x_replay() {
    let batch = archive::Batch::default();
    batch.schedule_error("X 长文计划错误".into());
    let (tx, rx) = mpsc::channel();
    batch.watch(move |event| tx.send(event).unwrap());
    assert!(matches!(rx.try_recv(), Ok(Event::ScheduleError { .. })));
    batch.youtube_changed(Some("YouTube 计划错误".into()));
    assert!(matches!(
        rx.try_recv(),
        Ok(Event::YoutubeChanged { error: Some(_) })
    ));
    batch.youtube_changed(None);
    assert!(matches!(
        rx.try_recv(),
        Ok(Event::YoutubeChanged { error: None })
    ));
    let (tx, rx) = mpsc::channel();
    batch.watch(move |event| tx.send(event).unwrap());
    assert!(matches!(rx.try_recv(), Ok(Event::ScheduleError { .. })));
    assert!(rx.try_recv().is_err());
}
