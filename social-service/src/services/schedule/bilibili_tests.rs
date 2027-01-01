use super::*;
use crate::models::{
    account::{Platform, Profile},
    schedule::BilibiliPlan,
};
use std::{
    fs,
    sync::{Arc, Barrier},
};
fn clock(day: u32, hour: u32) -> DateTime<Local> {
    chrono::NaiveDate::from_ymd_opt(2090, 1, day)
        .unwrap()
        .and_hms_opt(hour, 0, 0)
        .unwrap()
        .and_local_timezone(Local)
        .earliest()
        .unwrap()
}
fn changes(youtube: Option<CookieChange>, bilibili: Option<CookieChange>) -> CookieChanges {
    CookieChanges { youtube, bilibili }
}
#[test]
fn bilibili_plan_and_both_cookie_changes_commit_together_or_not_at_all() -> ImportResult<()> {
    let root = tempfile::tempdir()?;
    let data = root.path();
    let yt = data.join("youtube.cookies");
    let bili = data.join("bilibili.cookies");
    fs::write(&yt, "private youtube")?;
    fs::write(&bili, "private bilibili")?;
    let (settings, mut schedule) = browser::configuration(data)?;
    schedule.plan.youtube.times = vec!["11:00".into()];
    schedule.plan.bilibili = BilibiliPlan {
        enabled: true,
        times: vec!["18:00".into(), "09:00".into()],
        use_gpu: true,
    };
    save_platforms_at(
        data,
        settings.clone(),
        schedule.plan.clone(),
        changes(
            Some(CookieChange::Replace(yt.clone())),
            Some(CookieChange::Replace(bili.clone())),
        ),
        || clock(1, 8),
    )?;
    let config = browser::configuration(data)?.1;
    assert_eq!(config.plan.bilibili.times, vec!["09:00", "18:00"]);
    assert_eq!(config.bilibili_through, Some(clock(1, 8).naive_local()));
    assert_eq!(
        (config.youtube_cookies, config.bilibili_cookies),
        (Some(yt.clone()), Some(bili.clone()))
    );
    let before = fs::read(data.join("browser.json"))?;
    assert!(save_with_cookies(
        data,
        settings.clone(),
        schedule.plan.clone(),
        changes(
            Some(CookieChange::Clear),
            Some(CookieChange::Replace(data.join("absent")))
        )
    )
    .is_err());
    assert_eq!(fs::read(data.join("browser.json"))?, before);
    let public = serde_json::to_string(&configuration(data)?)?;
    assert!(!public.contains("private bilibili"));
    assert!(!public.contains(&data.to_string_lossy().to_string()));
    save_with_cookies(
        data,
        settings,
        schedule.plan,
        changes(Some(CookieChange::Keep), Some(CookieChange::Clear)),
    )?;
    let config = browser::configuration(data)?.1;
    assert_eq!(config.youtube_cookies, Some(yt));
    assert!(config.bilibili_cookies.is_none());
    assert_eq!(fs::read_to_string(bili)?, "private bilibili");
    Ok(())
}
#[test]
fn old_save_uses_bilibili_values_read_under_the_configuration_lock() -> ImportResult<()> {
    let root = tempfile::tempdir()?;
    let data = root.path();
    let (settings, config) = browser::configuration(data)?;
    save(data, settings.clone(), config.plan.clone())?;
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .open(data.join("schedule.lock"))?;
    lock.lock()?;
    let barrier = Arc::new(Barrier::new(2));
    let child_barrier = barrier.clone();
    let child_data = data.to_owned();
    let child = std::thread::spawn(move || {
        child_barrier.wait();
        save_with_cookies(&child_data, settings, config.plan, CookieChange::Keep)
    });
    barrier.wait();
    // Emulate an earlier lock owner publishing a newer Bilibili segment after the old caller read its draft.
    let (_, mut current) = browser::configuration(data)?;
    current.plan.bilibili = BilibiliPlan {
        enabled: false,
        times: vec!["19:30".into()],
        use_gpu: true,
    };
    // browser::configuration is read-only and does not acquire schedule.lock.
    let mut object: serde_json::Value =
        serde_json::from_slice(&fs::read(data.join("browser.json"))?)?;
    object["schedule"] = serde_json::to_value(&current)?;
    fs::write(data.join("browser.json"), serde_json::to_vec(&object)?)?;
    drop(lock);
    child.join().unwrap()?;
    let actual = browser::configuration(data)?.1;
    assert_eq!(actual.plan.bilibili, current.plan.bilibili);
    Ok(())
}
#[test]
fn bilibili_claims_latest_missed_slot_once_and_resumes_only_future_slots() -> ImportResult<()> {
    let root = tempfile::tempdir()?;
    let data = root.path();
    let uid = "123";
    let accounts = crate::repositories::account::Accounts::open(data)?;
    let id = accounts
        .follow(
            &Profile {
                platform: Platform::Bilibili,
                handle: uid.into(),
                url: format!("https://space.bilibili.com/{uid}"),
            },
            "合成UP主",
            "",
            true,
        )?
        .unwrap();
    crate::db::open(data)?.execute(
        "UPDATE followed_accounts SET bilibili_enabled_ms=0 WHERE id=?1",
        [id],
    )?;
    let (settings, mut config) = browser::configuration(data)?;
    config.plan.bilibili = BilibiliPlan {
        enabled: true,
        times: vec!["09:00".into(), "18:00".into()],
        use_gpu: false,
    };
    save_platforms_at(
        data,
        settings.clone(),
        config.plan.clone(),
        changes(None, Some(CookieChange::Keep)),
        || clock(1, 8),
    )?;
    let task = claim_bilibili(data, || clock(3, 20))?.unwrap();
    assert_eq!(
        browser::configuration(data)?.1.bilibili_through,
        Some(clock(3, 18).naive_local())
    );
    assert!(claim_bilibili(data, || clock(3, 20))?.is_none()); // lease owns this run
    task.abandon(data)?;
    assert!(claim_bilibili(data, || clock(3, 20))?.is_none());
    config.plan.bilibili.enabled = false;
    save_platforms_at(
        data,
        settings.clone(),
        config.plan.clone(),
        changes(None, Some(CookieChange::Keep)),
        || clock(4, 8),
    )?;
    assert!(claim_bilibili(data, || clock(8, 20))?.is_none());
    config.plan.bilibili.enabled = true;
    save_platforms_at(
        data,
        settings,
        config.plan,
        changes(None, Some(CookieChange::Keep)),
        || clock(9, 12),
    )?;
    assert!(claim_bilibili(data, || clock(9, 12))?.is_none());
    let task = claim_bilibili(data, || clock(9, 18))?.unwrap();
    task.abandon(data)?;
    assert!(browser::configuration(data)?.1.youtube_through.is_none());
    Ok(())
}
#[test]
fn invalid_bilibili_times_do_not_replace_existing_configuration() -> ImportResult<()> {
    let root = tempfile::tempdir()?;
    let data = root.path();
    let (settings, mut config) = browser::configuration(data)?;
    for times in [
        vec![],
        vec!["09:00".into(), "09:00".into()],
        vec!["9:00".into()],
        vec!["24:00".into()],
    ] {
        config.plan.bilibili.enabled = true;
        config.plan.bilibili.times = times;
        assert!(save_with_cookies(
            data,
            settings.clone(),
            config.plan.clone(),
            changes(None, Some(CookieChange::Keep))
        )
        .is_err());
    }
    assert!(!data.join("browser.json").exists());
    Ok(())
}
