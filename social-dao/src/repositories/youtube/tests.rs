use super::{lease, Youtube};
use crate::{
    db,
    models::{
        account::{Platform, Profile},
        youtube::*,
        ImportResult,
    },
    repositories::account::Accounts,
};
use chrono::{Days, NaiveDate};
use rusqlite::params;
use std::{path::Path, thread};

fn video(id: &str, channel_id: &str, published_date: &str) -> Video {
    Video {
        id: id.into(),
        channel_id: channel_id.into(),
        channel_handle_key: None,
        channel_name: format!("频道{channel_id}"),
        title: format!("素材{id}"),
        url: format!("https://www.youtube.com/watch?v={id}"),
        published_date: published_date.into(),
        duration_ms: Some(30_000),
    }
}

fn transcript() -> Transcript {
    Transcript {
        text: "  拣货员比例 50%_\n原样保存\n".into(),
        language: Some("zh-Hans".into()),
        segments: vec![
            TranscriptSegment {
                start_ms: Some(2_100),
                end_ms: None,
                text: "拣货员".into(),
                append: true,
                offsets: vec![TranscriptWordOffset {
                    offset_ms: 23,
                    text: "拣".into(),
                }],
            },
            TranscriptSegment {
                start_ms: None,
                end_ms: None,
                text: "无时间".into(),
                append: false,
                offsets: vec![],
            },
        ],
    }
}

fn snapshot(observed_ms: i64, planned_ms: Option<i64>, values: [Option<i64>; 3]) -> MetricSnapshot {
    MetricSnapshot {
        observed_ms,
        planned_ms,
        observed_date: planned_ms.map(|_| day(1)),
        values: Metrics {
            views: values[0],
            likes: values[1],
            comments: values[2],
        },
    }
}

fn follow(data: &Path, platform: Platform, handle: &str, enabled: bool) -> ImportResult<i64> {
    Ok(Accounts::open(data)?
        .follow(
            &Profile {
                platform,
                handle: handle.into(),
                url: match platform {
                    Platform::X => format!("https://x.com/{handle}"),
                    Platform::Youtube => format!("https://www.youtube.com/@{handle}"),
                    Platform::Bilibili => format!("https://space.bilibili.com/{handle}"),
                },
            },
            handle,
            "",
            enabled,
        )?
        .expect("fixture account is new"))
}

#[test]
fn channel_profile_refresh_is_atomic_and_shared_by_archives_and_favorites() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    let id = follow(data, Platform::Youtube, "same", false)?;
    let x = follow(data, Platform::X, "same", true)?;
    let accounts = Accounts::open(data)?;
    let repo = Youtube::open(data)?;
    repo.archive(
        &video("v", "channel", "2026-12-01"),
        &transcript(),
        None,
        &[],
    )?;
    repo.set_favorite("v", true)?;
    accounts.save_youtube_profile(id, "channel", "旧名称", Some("old"))?;
    accounts.save_youtube_profile(id, "channel", "新名称", Some("new"))?;
    assert_eq!(accounts.get(id)?.name, "新名称");
    accounts.edit(id, "自定义", "笔记")?;
    accounts.save_youtube_profile(id, "channel", "升级频道", None)?;
    assert!(accounts
        .save_youtube_profile(id, "different", "错误", Some("bad"))
        .is_err());
    assert!(accounts
        .save_youtube_profile(x, "channel", "错误", Some("bad"))
        .is_err());
    let saved = accounts.get(id)?;
    assert_eq!(
        (saved.name.as_str(), saved.notes.as_str(), saved.enabled),
        ("自定义", "笔记", false)
    );
    assert_eq!(accounts.get(x)?.name, "same");
    accounts.set_state(id, false, false)?;
    assert!(accounts
        .save_youtube_profile(id, "channel", "已取消", Some("bad"))
        .is_err());
    assert_eq!(accounts.youtube_avatars()?["channel"], "new");
    assert_eq!(repo.channels()?[0].name, "升级频道");
    for favorites_only in [false, true] {
        let rows = repo.list(&ListQuery {
            favorites_only,
            keyword: Some("升级频道".into()),
            ..Default::default()
        })?;
        assert_eq!(rows[0].video.channel_name, "升级频道");
        let matches = repo.list(&ListQuery {
            favorites_only,
            keyword: Some("sjpd".into()),
            ..Default::default()
        })?;
        assert_eq!(matches[0].channel_spans, [(0, 4)]);
    }
    Ok(())
}

#[test]
fn archive_keeps_unfollowed_transcript_and_metrics_atomic() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let repo = Youtube::open(tmp.path())?;
    assert!(repo.list(&ListQuery::default())?.is_empty());
    assert!(repo.history()?.is_empty());
    let v = video("Ab", "UCone", "2026-12-01");
    let text = transcript();
    let mut empty = text.clone();
    empty.text = "\n\t　 ".into();
    assert!(repo.archive(&v, &empty, None, &[]).is_err());
    assert!(repo
        .archive(
            &v,
            &text,
            None,
            &[snapshot(1, None, [Some(-1), None, None])]
        )
        .is_err());
    assert!(!repo.contains(&v.id)?);
    let initial = snapshot(100, Some(90), [Some(0), None, Some(13)]);
    let image = [0xff, 0xd8, 0xff, 1];
    assert!(repo.archive(&v, &text, Some(&image), std::slice::from_ref(&initial))?);
    let replacement = Transcript {
        text: "不能替换".into(),
        ..text.clone()
    };
    assert!(!repo.archive(
        &v,
        &replacement,
        None,
        &[snapshot(200, None, [Some(9), None, None])]
    )?);
    assert!(repo.archive(&video("ab", "UCone", "2026-12-02"), &text, None, &[])?);
    drop(repo);

    let repo = Youtube::open(tmp.path())?;
    let detail = repo.detail(&v.id)?.unwrap();
    assert_eq!(detail.transcript, text);
    assert_eq!(detail.summary.video, v);
    assert!(detail.summary.has_cover);
    assert_eq!(repo.cover(&v.id)?, Some(image.to_vec()));
    assert_eq!(repo.cover("ab")?, None);
    assert!(repo.cover("missing").is_err());
    assert_eq!(repo.metric_history(&v.id)?.snapshots, vec![initial]);
    assert!(Accounts::open(tmp.path())?.list()?.is_empty());
    Ok(())
}

#[test]
fn concurrent_archive_keeps_the_winning_transcript_and_snapshot_together() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    let repo = Youtube::open(data)?;
    let v = video("same", "UCone", "2026-12-01");
    let writes = thread::scope(|scope| {
        let save = |ordinal: i64| {
            let text = Transcript {
                text: ordinal.to_string(),
                ..transcript()
            };
            let metrics = snapshot(100, Some(90), [Some(ordinal), None, None]);
            Youtube::open(data)?.archive(&v, &text, None, std::slice::from_ref(&metrics))
        };
        let first = scope.spawn(move || save(1));
        let second = scope.spawn(move || save(2));
        [first.join().unwrap(), second.join().unwrap()]
    });
    let [first, second] = writes;
    let (first, second) = (first?, second?);
    assert_ne!(first, second);
    let winner: i64 = if first { 1 } else { 2 };
    assert_eq!(
        repo.detail(&v.id)?.unwrap().transcript.text,
        winner.to_string()
    );
    assert_eq!(
        repo.metric_history(&v.id)?.snapshots,
        [snapshot(100, Some(90), [Some(winner), None, None])]
    );
    Ok(())
}

#[test]
fn list_searches_literal_text_and_filters_sorts_and_pages_deterministically() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let repo = Youtube::open(tmp.path())?;
    let a = video("a", "UCone", "2026-12-01");
    let b = video("b", "UCone", "2026-12-01");
    let c = video("c", "UCtwo", "2026-12-31");
    let text = transcript();
    let different = Transcript {
        text: "另一个正文".into(),
        ..text.clone()
    };
    repo.archive(
        &a,
        &text,
        None,
        &[snapshot(3, None, [Some(0), Some(3), Some(7)])],
    )?;
    repo.archive(
        &b,
        &text,
        None,
        &[snapshot(3, None, [Some(4), Some(3), Some(8)])],
    )?;
    repo.archive(&c, &different, None, &[])?;
    let ids = |query: ListQuery| -> ImportResult<Vec<String>> {
        Ok(repo
            .list(&query)?
            .into_iter()
            .map(|row| row.video.id)
            .collect())
    };
    assert_eq!(ids(ListQuery::default())?, ["c", "a", "b"]);
    assert_eq!(
        ids(ListQuery {
            keyword: Some("拣货员".into()),
            channel_id: Some("UCone".into()),
            from_date: Some("2026-12-01".into()),
            to_date: Some("2026-12-01".into()),
            limit: Some(1),
            offset: 1,
            ..ListQuery::default()
        })?,
        ["b"]
    );
    assert_eq!(
        ids(ListQuery {
            keyword: Some("%_".into()),
            ..ListQuery::default()
        })?,
        ["a", "b"]
    );
    assert_eq!(
        ids(ListQuery {
            keyword: Some("素材C".into()),
            ..ListQuery::default()
        })?,
        ["c"]
    );
    assert_eq!(
        ids(ListQuery {
            keyword: Some("频道UCtwo".into()),
            ..ListQuery::default()
        })?,
        ["c"]
    );
    for (sort, expected) in [
        (Sort::Views, ["b", "a", "c"]),
        (Sort::Likes, ["a", "b", "c"]),
        (Sort::Comments, ["b", "a", "c"]),
    ] {
        assert_eq!(
            ids(ListQuery {
                sort,
                ..ListQuery::default()
            })?,
            expected
        );
    }
    assert_eq!(
        repo.channels()
            .map(|channels| channels.into_iter().map(|c| c.id).collect::<Vec<_>>())?,
        ["UCone", "UCtwo"]
    );
    Ok(())
}

#[test]
fn publication_dates_round_trip_and_use_closed_ranges_with_stable_same_day_order(
) -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let repo = Youtube::open(tmp.path())?;
    let text = transcript();
    for date in [
        "",
        "2025-02-29",
        "2024-04-31",
        "2024-2-29",
        "2024-02-29T00:00:00Z",
    ] {
        assert!(repo
            .archive(&video("bad", "UCone", date), &text, None, &[])
            .is_err());
    }
    assert!(!repo.contains("bad")?);
    for (id, channel, date) in [
        ("before", "UCone", "2023-12-30"),
        ("lower", "UCone", "2023-12-31"),
        ("z", "UCone", "2024-02-29"),
        ("a", "UCone", "2024-02-29"),
        ("other-channel", "UCtwo", "2024-02-29"),
        ("after", "UCone", "2024-03-01"),
    ] {
        repo.archive(&video(id, channel, date), &text, None, &[])?;
    }
    assert_eq!(
        repo.detail("a")?.unwrap().summary.video.published_date,
        "2024-02-29"
    );
    let from = "2023-12-31";
    let to = "2024-02-29";
    let rows = repo.list(&ListQuery {
        from_date: Some(from.into()),
        to_date: Some(to.into()),
        channel_id: Some("UCone".into()),
        ..ListQuery::default()
    })?;
    assert_eq!(
        rows.into_iter().map(|r| r.video.id).collect::<Vec<_>>(),
        ["a", "z", "lower"]
    );
    let candidates = repo.metric_candidates("UCone", from, to)?;
    assert_eq!(
        candidates
            .into_iter()
            .map(|r| r.video.id)
            .collect::<Vec<_>>(),
        ["a", "z", "lower"]
    );
    Ok(())
}

#[test]
fn lease_excludes_other_youtube_tasks_until_drop_without_locking_x_or_other_directories(
) -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path().join("data");
    let other = tmp.path().join("other");
    let youtube = lease(&data)?.expect("first YouTube task acquires data-directory lock");
    assert!(lease(&data)?.is_none());
    let short_post = crate::repositories::short_post::lease(&data)?;
    assert!(short_post.is_some());
    let other_youtube = lease(&other)?;
    assert!(other_youtube.is_some());
    drop(youtube);
    assert!(lease(&data)?.is_some());
    Ok(())
}

#[test]
fn metric_candidates_keep_scheduled_and_manual_observations_separate() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let repo = Youtube::open(tmp.path())?;
    let v = video("sample", "UCone", "2026-12-01");
    let scheduled = snapshot(100, Some(90), [Some(10), None, Some(1)]);
    repo.archive(&v, &transcript(), None, std::slice::from_ref(&scheduled))?;
    repo.archive(
        &video("outside", "UCone", "2026-11-30"),
        &transcript(),
        None,
        &[],
    )?;
    repo.archive(
        &video("other", "UCtwo", "2026-12-01"),
        &transcript(),
        None,
        &[],
    )?;
    assert!(repo
        .metric_candidates("UCone", "2026-12-02", "2026-12-31")?
        .is_empty());
    assert!(!repo.save_metrics(&v.id, &snapshot(110, Some(90), [Some(12), None, None]))?);
    assert!(!repo.save_metrics(&v.id, &snapshot(115, Some(95), [None, None, None]))?);
    let manual = snapshot(120, None, [None, Some(0), None]);
    let later = snapshot(130, None, [Some(12), None, None]);
    assert!(repo.save_metrics(&v.id, &manual)?);
    assert!(repo.save_metrics(&v.id, &later)?);
    let candidates = repo.metric_candidates("UCone", "2026-12-01", "2026-12-01")?;
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].video, v);
    assert_eq!(candidates[0].last_planned_ms, Some(90));
    assert_eq!(candidates[0].last_automatic_date, Some(day(1)));
    let history = repo.metric_history(&v.id)?;
    assert_eq!(history.snapshots, [later, manual, scheduled]);
    assert_eq!(history.latest.views.unwrap().count, 12);
    assert_eq!(history.latest.likes.unwrap().count, 0);
    assert_eq!(history.latest.comments.unwrap().observed_ms, 100);
    assert_eq!(
        repo.detail(&v.id)?
            .unwrap()
            .summary
            .metrics
            .likes
            .unwrap()
            .observed_ms,
        120
    );
    Ok(())
}

#[test]
fn binding_enable_slot_and_progress_are_per_channel_and_platform() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    let accounts = Accounts::open(data)?;
    let repo = Youtube::open(data)?;
    let x = follow(data, Platform::X, "same", true)?;
    let a = follow(data, Platform::Youtube, "same", true)?;
    let b = follow(data, Platform::Youtube, "other", false)?;
    assert_ne!(x, a);
    assert!(accounts.bind_youtube_channel(x, "UCone").is_err());
    assert!(accounts.youtube_channel_id(x).is_err());
    assert_eq!(accounts.youtube_channel_id(a)?, None);
    accounts.bind_youtube_channel(a, "UCone")?;
    accounts.bind_youtube_channel(a, "UCone")?;
    assert!(accounts.bind_youtube_channel(a, "ucOne").is_err());
    assert!(accounts.bind_youtube_channel(b, "UCone").is_err());
    accounts.bind_youtube_channel(b, "UCtwo")?;
    assert_eq!(accounts.youtube_channel_id(a)?.as_deref(), Some("UCone"));

    let db = db::open(data)?;
    db.execute(
        "UPDATE followed_accounts SET youtube_enabled_ms=100 WHERE id=?1",
        [a],
    )?;
    accounts.edit(a, "新名称", "备注")?;
    accounts.set_state(a, true, true)?;
    assert!(accounts.youtube_scheduled(100)?.is_empty());
    assert_eq!(accounts.youtube_scheduled(101)?[0].id, a);
    accounts.set_state(a, true, false)?;
    assert!(accounts.youtube_scheduled(i64::MAX)?.is_empty());
    accounts.set_state(a, true, true)?;
    assert!(accounts.youtube_scheduled(101)?.is_empty());
    assert_eq!(accounts.youtube_scheduled(i64::MAX)?[0].id, a);

    db.execute(
        "INSERT INTO account_sync VALUES (?1,'article',1,2,3,NULL)",
        [x],
    )?;
    assert!(repo.anchor_channel(x, day(1), 20).is_err());
    assert_eq!(repo.anchor_channel(a, day(10), 20)?, day(10));
    assert_eq!(repo.anchor_channel(b, day(15), 20)?, day(15));
    repo.finish_channel(a, None, Some("测试失败"))?;
    assert_eq!(repo.anchor_channel(a, day(11), 21)?, day(10));
    repo.finish_channel(a, Some(day(20)), None)?;
    repo.finish_channel(a, None, Some("测试失败"))?;
    repo.finish_channel(a, Some(day(19)), None)?;
    accounts.set_state(a, false, false)?;
    assert_eq!(follow(data, Platform::Youtube, "same", false)?, a);
    assert_eq!(accounts.youtube_channel_id(a)?.as_deref(), Some("UCone"));
    assert_eq!(repo.anchor_channel(a, day(12), 23)?, day(20));
    assert_eq!(repo.anchor_channel(b, day(16), 21)?, day(15));
    assert_eq!(
        db.query_row(
            "SELECT through_ms FROM account_sync WHERE account_id=?1 AND content_type='article'",
            [x],
            |r| r.get::<_, i64>(0)
        )?,
        2
    );
    Ok(())
}

fn task(started_ms: i64, planned_ms: Option<i64>, source_task_id: Option<i64>) -> NewTask {
    NewTask {
        kind: TaskKind::Channels,
        started_ms,
        planned_ms,
        source_task_id,
        trigger: if source_task_id.is_some() {
            TaskTrigger::Retry
        } else if planned_ms.is_some() {
            TaskTrigger::Scheduled
        } else {
            TaskTrigger::Manual
        },
    }
}

fn day(offset: u64) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 11, 1).unwrap() + Days::new(offset)
}

fn channel_target(account_id: i64, from: u64, to: u64) -> AttemptTarget {
    AttemptTarget {
        stage: AttemptStage::Channel,
        account_id: Some(account_id),
        channel_id: Some("UCone".into()),
        video_id: None,
        name: "频道".into(),
        window: Some(Window {
            from_date: day(from),
            to_date: day(to),
        }),
        automatic_retry: false,
    }
}

fn attempt_result(
    status: AttemptStatus,
    complete_scan: bool,
    missing: Option<&str>,
    reason: Option<&str>,
) -> AttemptResult {
    AttemptResult {
        status,
        complete_scan,
        added: 0,
        failures: missing
            .into_iter()
            .map(|id| VideoFailure {
                video_id: id.into(),
                reason: "无有效逐字稿".into(),
            })
            .collect(),
        reason: reason.map(str::to_owned),
    }
}

#[test]
fn start_task_claims_slot_once_and_rolls_back_targets_on_failure() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    let a = follow(data, Platform::Youtube, "one", true)?;
    let x = follow(data, Platform::X, "one", true)?;
    let target = channel_target(a, 10, 20);
    assert!(Youtube::open(data)?
        .start_task(
            &task(21, Some(20), None),
            &[target.clone(), channel_target(x, 10, 20)]
        )
        .is_err());
    assert!(Youtube::open(data)?.scheduled_task(20)?.is_none());
    let claims = thread::scope(|scope| {
        let claim = || {
            Youtube::open(data)?
                .start_task(&task(21, Some(20), None), std::slice::from_ref(&target))
        };
        let first = scope.spawn(claim);
        let second = scope.spawn(claim);
        [first.join().unwrap(), second.join().unwrap()]
    });
    let [first, second] = claims;
    let (id, first_created) = first?;
    let (other_id, second_created) = second?;
    assert_eq!(id, other_id);
    assert_ne!(first_created, second_created);
    let repo = Youtube::open(data)?;
    let details = repo.details(id)?.unwrap();
    assert_eq!(details.attempts.len(), 1);
    assert_eq!(details.attempts[0].target, target);
    assert_eq!(details.attempts[0].result.status, AttemptStatus::Pending);
    Ok(())
}

#[test]
fn recover_and_resume_keep_scheduled_target_windows_and_old_attempts() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    let a = follow(data, Platform::Youtube, "one", true)?;
    let repo = Youtube::open(data)?;
    let target = channel_target(a, 10, 20);
    let (id, _) = repo.start_task(&task(21, Some(20), None), std::slice::from_ref(&target))?;
    repo.begin_attempt(id, 1)?;
    assert!(repo.begin_attempt(id, 1).is_err());
    assert!(repo.finish_task(id, TaskStatus::Success, 24, None).is_err());
    assert_eq!(repo.recover(false)?, 1);
    assert_eq!(repo.recover(false)?, 0);
    let interrupted = repo.details(id)?.unwrap();
    assert_eq!(interrupted.task.status, TaskStatus::Interrupted);
    assert_eq!(interrupted.task.ended_ms, None);
    assert_eq!(interrupted.task.unresolved, 1);
    assert_eq!(
        interrupted.attempts[0].result.status,
        AttemptStatus::Interrupted
    );
    assert!(repo.resume_scheduled(id)?);
    let resumed = repo.details(id)?.unwrap();
    assert_eq!(resumed.task.started_ms, 21);
    assert_eq!(resumed.attempts[1].target, target);
    assert_eq!(resumed.attempts[1].result.status, AttemptStatus::Pending);
    repo.finish_attempt(
        id,
        2,
        Some("UCone"),
        &attempt_result(AttemptStatus::Success, true, None, None),
    )?;
    repo.finish_task(id, TaskStatus::Success, 30, None)?;
    assert!(!repo.resume_scheduled(id)?);
    let finished = repo.details(id)?.unwrap();
    assert_eq!(finished.task.ended_ms, Some(30));
    assert_eq!(finished.attempts[0].result, interrupted.attempts[0].result);
    assert!(finished.attempts[0].resolved);
    assert_eq!(finished.task.unresolved, 0);
    Ok(())
}

#[test]
fn later_channel_success_resolves_failures_without_rewriting_attempts() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let a = follow(tmp.path(), Platform::Youtube, "one", true)?;
    let repo = Youtube::open(tmp.path())?;
    let original = channel_target(a, 10, 50);
    let (id, _) = repo.start_task(&task(51, None, None), std::slice::from_ref(&original))?;
    let failure = attempt_result(
        AttemptStatus::Partial,
        false,
        Some("old"),
        Some("列表不完整"),
    );
    repo.finish_attempt(id, 1, None, &failure)?;
    let mut automatic = original.clone();
    automatic.automatic_retry = true;
    let seq = repo.add_attempt(id, &automatic)?;
    repo.finish_attempt(id, seq, None, &failure)?;
    repo.finish_task(id, TaskStatus::Partial, 56, None)?;
    assert_eq!(repo.task(id)?.unwrap().unresolved, 1);
    repo.anchor_channel(a, day(20), 60)?;
    repo.finish_channel(a, Some(day(60)), None)?;
    let (narrow, _) = repo.start_task(&task(60, Some(58), None), &[channel_target(a, 20, 60)])?;
    repo.finish_attempt(
        narrow,
        1,
        None,
        &attempt_result(AttemptStatus::Success, true, None, None),
    )?;
    repo.finish_task(narrow, TaskStatus::Success, 61, None)?;
    assert!(!repo.contains("old")?);
    let details = repo.details(id)?.unwrap();
    assert_eq!(details.task.status, TaskStatus::Partial);
    assert_eq!(details.task.unresolved, 0);
    assert!(details.task.resolved);
    assert_eq!(details.attempts[0].result, failure);
    assert!(details.attempts.iter().all(|a| a.resolved));
    assert_eq!(repo.history()?[0].id, narrow);
    Ok(())
}

#[test]
fn repair_through_earlier_day_leaves_later_failure_pending() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let a = follow(tmp.path(), Platform::Youtube, "one", true)?;
    let repo = Youtube::open(tmp.path())?;
    let failure = attempt_result(AttemptStatus::Failed, false, Some("missed"), None);
    let success = attempt_result(AttemptStatus::Success, true, None, None);
    repo.anchor_channel(a, day(26), 10)?;
    repo.finish_channel(a, Some(day(26)), None)?;
    let fail = |started, day| -> ImportResult<i64> {
        let (id, _) = repo.start_task(
            &task(started, Some(started - 1), None),
            &[channel_target(a, 26, day)],
        )?;
        repo.finish_tracked_attempt((id, 1), None, &failure, a, None, Some("本轮失败"))?;
        repo.finish_task(id, TaskStatus::Failed, started + 1, None)?;
        Ok(id)
    };
    let older = fail(20, 27)?;
    let newer = fail(30, 28)?;
    let (retry, _) = repo.start_task(&task(40, None, Some(older)), &[channel_target(a, 26, 27)])?;
    repo.finish_tracked_attempt((retry, 1), None, &success, a, Some(day(27)), None)?;
    repo.finish_task(retry, TaskStatus::Success, 41, None)?;
    let same_day_later = fail(50, 27)?;
    for (id, resolved) in [(older, true), (newer, false), (same_day_later, false)] {
        let details = repo.details(id)?.unwrap();
        assert_eq!(details.task.status, TaskStatus::Failed);
        assert_eq!(details.task.unresolved, u32::from(!resolved));
        assert_eq!(details.task.resolved, resolved);
        assert_eq!(details.attempts[0].resolved, resolved);
        assert_eq!(details.attempts[0].result, failure);
    }
    Ok(())
}

#[test]
fn committed_archive_count_survives_interruption_without_double_counting() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let a = follow(tmp.path(), Platform::Youtube, "one", true)?;
    let repo = Youtube::open(tmp.path())?;
    repo.anchor_channel(a, day(10), 20)?;
    let (id, _) = repo.start_task(&task(21, Some(20), None), &[channel_target(a, 10, 20)])?;
    repo.begin_attempt(id, 1)?;
    let first = video("added", "UCone", "2026-11-20");
    let text = transcript();
    assert!(repo.archive_for_attempt(&first, &text, None, &[], Some((id, 1)))?);
    assert!(!repo.archive_for_attempt(&first, &text, None, &[], Some((id, 1)))?);
    let second = video("not-committed", "UCone", "2026-11-20");
    assert!(repo
        .archive_for_attempt(&second, &text, None, &[], Some((id, 2)))
        .is_err());
    assert!(!repo.contains(&second.id)?);
    assert_eq!(repo.task(id)?.unwrap().added, 1);
    assert_eq!(repo.details(id)?.unwrap().attempts[0].result.added, 1);

    // Reopen the same isolated database as startup recovery does after an abnormal exit.
    drop(repo);
    let repo = Youtube::open(tmp.path())?;
    assert_eq!(repo.recover(false)?, 1);
    let recovered = repo.details(id)?.unwrap();
    assert_eq!(recovered.task.status, TaskStatus::Interrupted);
    assert_eq!(recovered.task.ended_ms, None);
    assert_eq!(recovered.task.added, 1);
    assert_eq!(recovered.attempts[0].result.added, 1);
    assert_eq!(repo.anchor_channel(a, day(20), 22)?, day(10));

    // A resumed task sees the first video as existing and only counts the new video.
    assert!(repo.resume_scheduled(id)?);
    repo.begin_attempt(id, 2)?;
    assert!(!repo.archive_for_attempt(&first, &text, None, &[], Some((id, 2)))?);
    assert!(repo.archive_for_attempt(&second, &text, None, &[], Some((id, 2)))?);
    let success = attempt_result(AttemptStatus::Success, true, None, None);
    repo.finish_tracked_attempt((id, 2), None, &success, a, Some(day(20)), None)?;
    repo.finish_task(id, TaskStatus::Success, 30, None)?;
    let finished = repo.details(id)?.unwrap();
    assert_eq!(finished.task.added, 2);
    assert_eq!(finished.attempts[0].result.added, 1);
    assert_eq!(finished.attempts[1].result.added, 1);
    assert_eq!(repo.anchor_channel(a, day(21), 31)?, day(20));
    Ok(())
}

#[test]
fn unrelated_manual_range_does_not_resolve_a_channel_but_retry_does() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let a = follow(tmp.path(), Platform::Youtube, "one", true)?;
    let repo = Youtube::open(tmp.path())?;
    let target = channel_target(a, 10, 20);
    let (id, _) = repo.start_task(&task(21, None, None), std::slice::from_ref(&target))?;
    let failure = attempt_result(
        AttemptStatus::Partial,
        false,
        Some("missing"),
        Some("日期未确认"),
    );
    repo.finish_attempt(id, 1, None, &failure)?;
    repo.finish_task(id, TaskStatus::Partial, 22, None)?;
    let success = attempt_result(AttemptStatus::Success, true, None, None);
    repo.anchor_channel(a, day(10), 23)?;
    for source in [None, Some(id)] {
        let (later, _) = repo.start_task(&task(23, None, source), std::slice::from_ref(&target))?;
        if source.is_some() {
            repo.finish_tracked_attempt((later, 1), None, &success, a, Some(day(20)), None)?;
        } else {
            repo.finish_attempt(later, 1, None, &success)?;
        }
        repo.finish_task(later, TaskStatus::Success, 24, None)?;
        assert_eq!(
            repo.task(id)?.unwrap().unresolved,
            u32::from(source.is_none())
        );
    }
    assert_eq!(repo.details(id)?.unwrap().attempts[0].result, failure);
    Ok(())
}

#[test]
fn archiving_one_video_does_not_resolve_a_channel_and_metrics_are_not_repairable(
) -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let a = follow(tmp.path(), Platform::Youtube, "one", true)?;
    let repo = Youtube::open(tmp.path())?;
    let target = channel_target(a, 10, 20);
    let (id, _) = repo.start_task(&task(21, None, None), &[target])?;
    let metrics = AttemptTarget {
        stage: AttemptStage::Metrics,
        account_id: Some(a),
        channel_id: Some("UCone".into()),
        video_id: Some("existing".into()),
        name: "互动".into(),
        window: None,
        automatic_retry: false,
    };
    let metric_seq = repo.add_attempt(id, &metrics)?;
    let result = attempt_result(AttemptStatus::Partial, true, Some("missed"), None);
    repo.finish_attempt(id, 1, None, &result)?;
    repo.finish_attempt(
        id,
        metric_seq,
        None,
        &attempt_result(AttemptStatus::Failed, false, None, Some("互动失败")),
    )?;
    repo.finish_task(id, TaskStatus::Partial, 23, None)?;
    assert_eq!(repo.task(id)?.unwrap().unresolved, 1);
    repo.archive(
        &video("missed", "UCone", "2026-10-10"),
        &transcript(),
        None,
        &[],
    )?;
    let details = repo.details(id)?.unwrap();
    assert_eq!(details.task.unresolved, 1);
    assert!(!details.attempts[0].resolved);
    assert_eq!(details.attempts[0].result, result);
    assert!(!details.attempts[1].resolved);
    assert_eq!(
        details.attempts[1].result.reason.as_deref(),
        Some("互动失败")
    );
    assert!(repo
        .finish_attempt(
            id,
            1,
            None,
            &attempt_result(AttemptStatus::Success, true, None, None)
        )
        .is_err());
    assert_eq!(
        db::open(tmp.path())?.query_row(
            "SELECT status FROM youtube_tasks WHERE id=?1",
            params![id],
            |r| r.get::<_, String>(0)
        )?,
        "partial"
    );
    Ok(())
}

#[test]
fn desktop_cards_search_title_and_channel_but_not_transcript() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let repo = Youtube::open(tmp.path())?;
    for (id, title) in [("a", "其他"), ("b", "🚀实力评测"), ("c", "实力对比")] {
        repo.archive(
            &Video {
                title: title.into(),
                channel_name: "科技生活".into(),
                ..video(id, "UCone", "2026-12-01")
            },
            &Transcript {
                text: "实力和独有词".into(),
                ..transcript()
            },
            None,
            &[],
        )?;
    }
    repo.set_favorite("a", true)?;
    repo.set_favorite("c", true)?;
    let search = |term: &str, offset, favorites_only| {
        repo.list_cards(&ListQuery {
            keyword: Some(term.into()),
            offset,
            limit: Some(1),
            favorites_only,
            ..Default::default()
        })
    };
    for term in ["shili", "实力", "sl", "shiL", "kj shili"] {
        let first = search(term, 0, false)?;
        assert_eq!(first[0].video.id, "b", "{term}");
        assert_eq!(first[0].title_spans, [(1, 3)]);
        assert_eq!(search(term, 1, false)?[0].video.id, "c");
        assert!(search(term, 2, false)?.is_empty());
        assert_eq!(search(term, 0, true)?[0].video.id, "c");
    }
    for term in ["独有词", "duyouci", "kj 独有词"] {
        assert!(search(term, 0, false)?.is_empty());
    }
    Ok(())
}

#[test]
fn channel_pinyin_matches_before_paging_and_highlights_original_characters() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let repo = Youtube::open(tmp.path())?;
    for (id, name) in [
        ("a", "其他"),
        ("b", "🚀Seven科技生活"),
        ("c", "🚀Seven科技生活"),
    ] {
        let v = Video {
            channel_name: name.into(),
            title: "科技评测".into(),
            ..video(id, "UCone", "2026-12-01")
        };
        repo.archive(&v, &transcript(), None, &[])?;
    }
    let find = |keyword: &str, offset| {
        repo.list(&ListQuery {
            keyword: Some(keyword.into()),
            offset,
            limit: Some(1),
            ..Default::default()
        })
    };
    for term in ["kej", "KEJI", "kj", "kji", "kej 评测"] {
        let rows = find(term, 0)?;
        assert_eq!(rows[0].video.id, "b", "{term}");
        assert_eq!(rows[0].channel_spans, [(6, 8)]);
    }
    assert_eq!(find("kej", 1)?[0].video.id, "c");
    assert!(find("kej", 2)?.is_empty());
    assert!(find("eji", 0)?.is_empty());
    assert!(find("kej 不存在", 0)?.is_empty());
    Ok(())
}

#[test]
fn list_matches_all_whitespace_separated_words_across_fields_before_paging() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let repo = Youtube::open(tmp.path())?;
    let phrase = Transcript {
        text: "逐字稿中有 50%_ ' OR 1=1".into(),
        ..transcript()
    };
    for (id, date, body) in [
        ("miss", "2027-01-01", transcript()),
        ("first", "2026-12-31", phrase.clone()),
        ("next", "2026-12-01", phrase.clone()),
    ] {
        let v = Video {
            title: "ÉDITORIAL".into(),
            channel_name: "資料頻道".into(),
            ..video(id, "UCone", date)
        };
        repo.archive(&v, &body, None, &[])?;
    }
    let find = |keyword: &str, offset| -> ImportResult<Vec<String>> {
        Ok(repo
            .list(&ListQuery {
                keyword: Some(keyword.into()),
                offset,
                limit: Some(1),
                ..ListQuery::default()
            })?
            .into_iter()
            .map(|item| item.video.id)
            .collect())
    };
    let words = "　éditorial\n50%_\t資料頻道  逐字稿 ' OR 1=1  ";
    assert_eq!(find(words, 0)?, ["first"]);
    assert_eq!(find(words, 1)?, ["next"]);
    assert!(find(words, 2)?.is_empty());
    assert!(find("éditorial 資料頻道 缺失詞", 0)?.is_empty());
    assert_eq!(find("　\t\n", 0)?, ["miss"]);
    Ok(())
}

#[test]
fn video_favorites_are_idempotent_and_counted_independently_of_search_and_paging(
) -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let repo = Youtube::open(tmp.path())?;
    let text = transcript();
    let a = video("XYZ", "UCone", "2026-12-01");
    let b = video("xyz", "UCone", "2026-12-31");
    let c = video("other", "UCtwo", "2027-01-01");
    for v in [&a, &b, &c] {
        repo.archive(v, &text, None, &[])?;
    }
    assert!(repo.set_favorite("missing", true).is_err());
    assert!(repo.set_favorite("missing", false).is_err());
    assert!(!repo.detail(&a.id)?.unwrap().summary.favorite);
    repo.set_favorite(&a.id, true)?;
    repo.set_favorite(&a.id, true)?;
    assert!(!repo.detail(&b.id)?.unwrap().summary.favorite);
    repo.set_favorite(&b.id, true)?;
    assert!(repo.save_metrics(&a.id, &snapshot(80, None, [Some(2), None, None]))?);
    assert!(!repo.archive(&a, &text, None, &[])?);
    drop(repo);
    drop(db::startup(tmp.path())?);
    let repo = Youtube::open(tmp.path())?;
    let query = ListQuery {
        favorites_only: true,
        limit: Some(1),
        ..ListQuery::default()
    };
    assert_eq!(repo.favorite_count()?, 2);
    assert_eq!(repo.list(&query)?[0].video.id, b.id);
    let page = repo.list(&ListQuery {
        offset: 1,
        ..query.clone()
    })?;
    assert_eq!(page[0].video.id, a.id);
    assert!(page[0].favorite);
    assert!(repo
        .list(&ListQuery {
            channel_id: Some(c.channel_id),
            ..query.clone()
        })?
        .is_empty());
    assert_eq!(repo.favorite_count()?, 2);
    repo.set_favorite(&b.id, false)?;
    repo.set_favorite(&b.id, false)?;
    assert_eq!(repo.favorite_count()?, 1);
    assert_eq!(repo.list(&query)?[0].video.id, a.id);
    assert!(!repo.detail(&b.id)?.unwrap().summary.favorite);
    assert_eq!(repo.detail(&a.id)?.unwrap().transcript, text);
    assert_eq!(repo.metric_history(&a.id)?.latest.views.unwrap().count, 2);
    Ok(())
}
