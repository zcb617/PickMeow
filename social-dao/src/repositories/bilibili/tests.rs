use super::*;
use crate::models::bilibili::{
    AttemptResult, AttemptStage, AttemptStatus, AttemptTarget, ChannelProfile, ListQuery, Metrics,
    NewTask, Restriction, RestrictionEvent, Sort, TaskKind, TaskStatus, TaskTrigger,
    TranscriptSegment, TranscriptWordOffset, Window,
};
use crate::{
    models::account::{Platform, Profile},
    repositories::account::Accounts,
};
use tempfile::tempdir;

const BV: &str = "BV1aaaaaaaaa";
const OTHER: &str = "BV1bbbbbbbbb";
fn day(s: &str) -> NaiveDate {
    s.parse().unwrap()
}
fn video(bvid: &str, count: u32) -> Video {
    Video {
        bvid: bvid.into(),
        channel_id: "123".into(),
        channel_name: "张三".into(),
        title: "编程教程".into(),
        url: format!("https://www.bilibili.com/video/{bvid}"),
        published_date: "2026-12-30".into(),
        duration_ms: Some(1200),
        part_count: count,
    }
}
fn parts(v: &Video) -> Vec<Part> {
    (1..=v.part_count)
        .map(|part| Part {
            part,
            title: format!("第{part}集"),
            url: format!("{}?p={part}", v.url),
            duration_ms: Some(1200),
        })
        .collect()
}
fn text() -> Transcript {
    Transcript {
        text: " 原文  换行\n保留标点！ TEST ÄÖ".into(),
        language: Some("zh".into()),
        segments: vec![TranscriptSegment {
            start_ms: Some(12),
            end_ms: None,
            text: " 原文".into(),
            append: false,
            offsets: vec![TranscriptWordOffset {
                offset_ms: 12,
                text: "原文".into(),
            }],
        }],
    }
}
fn snapshot(
    time: i64,
    planned: Option<i64>,
    views: Option<i64>,
    likes: Option<i64>,
    comments: Option<i64>,
) -> MetricSnapshot {
    MetricSnapshot {
        observed_ms: time,
        planned_ms: planned,
        observed_date: planned.map(|_| day("2026-12-30")),
        values: Metrics {
            views,
            likes,
            comments,
        },
    }
}
fn archive(repo: &Bilibili, v: &Video, p: u32) -> ImportResult<bool> {
    repo.archive(&Archive {
        video: v,
        part: &parts(v)[p as usize - 1],
        transcript: &text(),
        collected_ms: 100,
        cover: Some(b"cover"),
        snapshots: &[snapshot(100, Some(90), Some(10), None, Some(0))],
    })
}
fn follow(data: &Path, platform: Platform, handle: &str, enabled: bool) -> ImportResult<i64> {
    Accounts::open(data)?
        .follow(
            &Profile {
                platform,
                handle: handle.into(),
                url: format!("https://space.bilibili.com/{handle}"),
            },
            handle,
            "",
            enabled,
        )?
        .ok_or_else(|| "重复关注".into())
}
fn target(account_id: i64) -> AttemptTarget {
    AttemptTarget {
        stage: AttemptStage::Channel,
        account_id: Some(account_id),
        channel_id: Some("123".into()),
        video_id: None,
        name: "张三".into(),
        window: Some(Window {
            from_date: day("2026-12-01"),
            to_date: day("2026-12-30"),
        }),
        automatic_retry: false,
    }
}
fn task(trigger: TaskTrigger, planned_ms: Option<i64>) -> NewTask {
    NewTask {
        kind: TaskKind::Channels,
        trigger,
        source_task_id: None,
        planned_ms,
        started_ms: 100,
    }
}
fn result(status: AttemptStatus, complete_scan: bool) -> AttemptResult {
    AttemptResult {
        status,
        added: 0,
        placeholders_added: 0,
        complete_scan,
        failures: vec![],
        reason: None,
    }
}

#[test]
fn single_part_archive_is_atomic_exact_and_deduplicated() -> ImportResult<()> {
    let dir = tempdir()?;
    let repo = Bilibili::open(dir.path())?;
    let v = video(BV, 1);
    assert!(archive(&repo, &v, 1)?);
    assert!(!archive(&repo, &v, 1)?);
    let detail = repo.detail(BV)?.unwrap();
    assert_eq!(detail.transcript, text());
    assert_eq!(detail.part.collected_ms, 100);
    assert!(repo.contains_part(BV, 1)?);
    assert_eq!(repo.metric_history(BV)?.snapshots.len(), 1);
    assert_eq!(repo.cover(BV)?, Some(b"cover".to_vec()));
    assert_eq!(
        repo.archived_publications("123")?,
        [(BV.into(), v.published_date.clone())]
    );
    let bad = Transcript {
        text: " \n".into(),
        ..text()
    };
    assert!(repo
        .archive(&Archive {
            video: &video(OTHER, 1),
            part: &parts(&v)[0],
            transcript: &bad,
            collected_ms: 200,
            cover: None,
            snapshots: &[]
        })
        .is_err());
    assert!(!repo.contains(OTHER)?);
    Ok(())
}

#[test]
fn placeholders_complete_directory_preserving_collected_parts_and_favorite() -> ImportResult<()> {
    let dir = tempdir()?;
    let repo = Bilibili::open(dir.path())?;
    let v = video(BV, 3);
    assert!(archive(&repo, &v, 2)?);
    repo.set_favorite(BV, true)?;
    let favorite: i64 = repo.0.query_row(
        "SELECT favorite_ms FROM bilibili_videos WHERE bvid=?1",
        [BV],
        |r| r.get(0),
    )?;
    assert!(!repo.save_placeholder(&v, &parts(&v), None, &[])?);
    assert!(!repo.save_placeholder(&v, &parts(&v), None, &[])?);
    let detail = repo.video_detail(BV)?.unwrap();
    assert_eq!(detail.parts.len(), 3);
    assert_eq!(detail.summary.collected_parts, 1);
    assert!(detail.parts[0].transcript.is_none());
    assert_eq!(detail.parts[1].transcript, Some(text()));
    assert_eq!(detail.parts[1].collected_ms, Some(100));
    assert_eq!(repo.favorite_count()?, 1);
    assert!(archive(&repo, &v, 3)?);
    assert_eq!(repo.video_detail(BV)?.unwrap().summary.collected_parts, 2);
    assert_eq!(
        repo.0.query_row(
            "SELECT favorite_ms FROM bilibili_videos WHERE bvid=?1",
            [BV],
            |r| r.get::<_, i64>(0)
        )?,
        favorite
    );
    assert_eq!(repo.detail(&format!("{BV}_p3"))?.unwrap().part.part.part, 3);
    Ok(())
}

#[test]
fn invalid_directories_and_failed_attempt_counts_roll_back_everything() -> ImportResult<()> {
    let dir = tempdir()?;
    let repo = Bilibili::open(dir.path())?;
    let v = video(BV, 3);
    for ps in [
        vec![],
        parts(&v)[..2].to_vec(),
        vec![parts(&v)[0].clone(); 3],
    ] {
        assert!(repo.save_placeholder(&v, &ps, None, &[]).is_err());
    }
    assert!(!repo.contains(BV)?);
    assert!(repo
        .save_placeholder_for_attempt(&v, &parts(&v), None, &[], Some((999, 1)))
        .is_err());
    assert!(!repo.contains(BV)?);
    assert!(repo
        .archive_for_attempt(
            &Archive {
                video: &v,
                part: &parts(&v)[0],
                transcript: &text(),
                collected_ms: 1,
                cover: None,
                snapshots: &[]
            },
            Some((999, 1))
        )
        .is_err());
    assert!(!repo.contains(BV)?);
    let mut part = parts(&v)[0].clone();
    part.part = 4;
    assert!(repo
        .archive(&Archive {
            video: &v,
            part: &part,
            transcript: &text(),
            collected_ms: 1,
            cover: None,
            snapshots: &[]
        })
        .is_err());
    assert!(!repo.contains(BV)?);
    Ok(())
}

#[test]
fn cards_and_ai_have_separate_placeholder_and_transcript_search_semantics() -> ImportResult<()> {
    let dir = tempdir()?;
    let repo = Bilibili::open(dir.path())?;
    let v = video(BV, 3);
    assert!(repo.save_placeholder(&v, &parts(&v), Some(b"cover"), &[])?);
    assert_eq!(repo.list_cards(&ListQuery::default())?.len(), 1);
    assert!(repo.list(&ListQuery::default())?.is_empty());
    assert!(repo.detail(BV)?.is_none());
    assert!(archive(&repo, &v, 2)?);
    let mut q = ListQuery {
        keyword: Some("原文".into()),
        ..Default::default()
    };
    assert_eq!(repo.list(&q)?.len(), 1);
    assert!(repo.list_cards(&q)?.is_empty());
    for keyword in ["编程", "bcjc", "biancheng", "张三", "zhangsan", "zs"] {
        q.keyword = Some(keyword.into());
        let cards = repo.list_cards(&q)?;
        assert_eq!(cards.len(), 1, "{keyword}");
        assert!(!cards[0].title_spans.is_empty() || !cards[0].channel_spans.is_empty());
        assert_eq!(repo.list(&q)?.len(), 1);
    }
    q.keyword = Some("äö".into());
    assert_eq!(repo.list(&q)?.len(), 1);
    assert!(repo.detail(BV)?.is_none());
    assert!(repo.detail(&format!("{BV}_p3"))?.is_none());
    Ok(())
}

#[test]
fn cards_filter_sort_paginate_and_keep_independent_latest_metric_values() -> ImportResult<()> {
    let dir = tempdir()?;
    let repo = Bilibili::open(dir.path())?;
    let a = video(BV, 1);
    let mut b = video(OTHER, 1);
    b.channel_id = "456".into();
    b.published_date = "2026-12-29".into();
    b.title = "另一个教程".into();
    archive(&repo, &a, 1)?;
    archive(&repo, &b, 1)?;
    repo.save_metrics(BV, &snapshot(200, None, None, Some(100), Some(0)))?;
    repo.save_metrics(OTHER, &snapshot(210, None, Some(99), Some(1), Some(4)))?;
    for (sort, id) in [
        (Sort::Published, BV),
        (Sort::Views, OTHER),
        (Sort::Likes, BV),
        (Sort::Comments, OTHER),
    ] {
        assert_eq!(
            repo.list_cards(&ListQuery {
                sort,
                ..Default::default()
            })?[0]
                .video
                .bvid,
            id
        );
    }
    let q = ListQuery {
        keyword: Some("教程".into()),
        offset: 1,
        limit: Some(1),
        ..Default::default()
    };
    assert_eq!(repo.list_cards(&q)?[0].video.bvid, OTHER);
    assert!(repo
        .list_cards(&ListQuery {
            limit: Some(0),
            ..Default::default()
        })?
        .is_empty());
    let q = ListQuery {
        channel_id: Some("123".into()),
        from_date: Some(a.published_date.clone()),
        to_date: Some(a.published_date.clone()),
        ..Default::default()
    };
    assert_eq!(repo.list_cards(&q)?.len(), 1);
    let latest = repo.list_cards(&q)?.remove(0).metrics;
    assert_eq!(latest.views.unwrap().count, 10);
    assert_eq!(latest.likes.unwrap().count, 100);
    assert_eq!(latest.comments.unwrap().count, 0);
    assert!(repo
        .list_cards(&ListQuery {
            favorites_only: true,
            ..Default::default()
        })?
        .is_empty());
    repo.set_favorite(BV, true)?;
    repo.set_favorite(BV, true)?;
    assert_eq!(repo.favorite_count()?, 1);
    assert_eq!(
        repo.list_cards(&ListQuery {
            favorites_only: true,
            ..Default::default()
        })?
        .len(),
        1
    );
    repo.set_favorite(BV, false)?;
    assert_eq!(repo.favorite_count()?, 0);
    assert!(repo.set_favorite("missing", true).is_err());
    assert!(repo.cover("missing").is_err());
    assert_eq!(repo.channels()?.len(), 2);
    Ok(())
}

#[test]
fn metrics_snapshots_deduplicate_slots_preserve_null_zero_and_calendar_dates() -> ImportResult<()> {
    let dir = tempdir()?;
    let repo = Bilibili::open(dir.path())?;
    archive(&repo, &video(BV, 1), 1)?;
    assert!(!repo.save_metrics(BV, &snapshot(200, Some(90), Some(99), None, None))?);
    assert!(!repo.save_metrics(BV, &snapshot(201, None, None, None, None))?);
    assert!(repo.save_metrics(BV, &snapshot(300, None, None, Some(0), None))?);
    assert!(repo.save_metrics(BV, &snapshot(300, None, None, None, Some(5)))?);
    let history = repo.metric_history(BV)?;
    assert_eq!(history.snapshots.len(), 3);
    assert_eq!(history.latest.views.unwrap().observed_ms, 100);
    assert_eq!(history.latest.likes.unwrap().count, 0);
    assert_eq!(history.latest.comments.unwrap().count, 5);
    let candidates = repo.metric_candidates("123", "2026-12-30", "2026-12-30")?;
    assert_eq!(candidates[0].last_planned_ms, Some(90));
    assert_eq!(candidates[0].last_automatic_date, Some(day("2026-12-30")));
    assert!(repo
        .metric_candidates("123", "2026-12-31", "2026-12-31")?
        .is_empty());
    assert!(repo
        .save_metrics("missing", &snapshot(300, None, Some(1), None, None))
        .is_err());
    assert!(repo.metric_history("missing").is_err());
    Ok(())
}

#[test]
fn accounts_platform_identity_activation_profile_and_progress_are_isolated() -> ImportResult<()> {
    let dir = tempdir()?;
    let data = dir.path();
    let repo = Bilibili::open(data)?;
    let accounts = Accounts::open(data)?;
    let x = follow(data, Platform::X, "123", true)?;
    let yt = follow(data, Platform::Youtube, "123", true)?;
    let b = follow(data, Platform::Bilibili, "123", true)?;
    assert_eq!(accounts.list()?.len(), 3);
    assert_eq!(accounts.bilibili_scheduled(i64::MAX)?.len(), 1);
    assert_eq!(accounts.youtube_scheduled(i64::MAX)?.len(), 1);
    assert_eq!(accounts.get(b)?.profile.platform, Platform::Bilibili);
    assert!(accounts.get(b)?.youtube_archive_id.is_none());
    let enabled: i64 = repo.0.query_row(
        "SELECT bilibili_enabled_ms FROM followed_accounts WHERE id=?1",
        [b],
        |r| r.get(0),
    )?;
    assert!(accounts.bilibili_scheduled(enabled)?.is_empty());
    accounts.set_state(b, true, false)?;
    assert!(accounts.bilibili_scheduled(i64::MAX)?.is_empty());
    accounts.set_state(b, true, true)?;
    assert_eq!(
        repo.anchor_channel(b, day("2026-10-01"), 10)?,
        day("2026-10-01")
    );
    repo.finish_channel(b, None, Some("412"))?;
    assert_eq!(
        repo.anchor_channel(b, day("2026-11-01"), 20)?,
        day("2026-10-01")
    );
    repo.finish_channel(b, Some(day("2026-12-30")), None)?;
    assert_eq!(
        repo.anchor_channel(b, day("2026-12-31"), 30)?,
        day("2026-12-30")
    );
    repo.finish_channel(b, Some(day("2026-12-29")), Some("失败"))?;
    assert_eq!(
        repo.channel_sync(b)?.unwrap().through_date,
        Some(day("2026-12-30"))
    );
    assert!(repo.anchor_channel(x, day("2026-10-01"), 10).is_err());
    assert!(repo.anchor_channel(yt, day("2026-10-01"), 10).is_err());
    accounts.save_bilibili_profile(b, "123", "新昵称", Some("data:image/png;base64,AA=="))?;
    assert_eq!(accounts.get(b)?.name, "新昵称");
    accounts.edit(b, "自定义昵称", "")?;
    accounts.save_bilibili_profile(b, "123", "另一个昵称", None)?;
    assert_eq!(accounts.get(b)?.name, "自定义昵称");
    assert_eq!(accounts.bilibili_avatars()?.len(), 1);
    assert!(accounts.youtube_avatars()?.is_empty());
    assert_eq!(repo.profile("123")?.unwrap().name, "另一个昵称");
    assert!(accounts
        .save_bilibili_profile(x, "123", "错误", None)
        .is_err());
    assert!(accounts
        .save_bilibili_profile(b, "999", "错误", None)
        .is_err());
    accounts.set_state(b, false, false)?;
    assert_eq!(accounts.list()?.len(), 2);
    assert!(accounts.find(Platform::Bilibili, "123")?.is_none());
    assert!(repo.channel_sync(b)?.is_some());
    assert_eq!(follow(data, Platform::Bilibili, "123", false)?, b);
    Ok(())
}

#[test]
fn task_claim_attempt_counts_restrictions_and_history_commit_with_archive() -> ImportResult<()> {
    let dir = tempdir()?;
    let data = dir.path();
    let repo = Bilibili::open(data)?;
    let id = follow(data, Platform::Bilibili, "123", true)?;
    let new = task(TaskTrigger::Scheduled, Some(90));
    let (task_id, created) = repo.start_task(&new, &[target(id)])?;
    assert!(created);
    assert_eq!(repo.start_task(&new, &[target(id)])?, (task_id, false));
    assert_eq!(repo.scheduled_task(90)?.unwrap().id, task_id);
    repo.begin_attempt(task_id, 1)?;
    let event = RestrictionEvent {
        at_ms: 110,
        reason: Restriction::Http412,
        paused: false,
    };
    repo.record_restriction(task_id, &event)?;
    let v = video(BV, 3);
    assert!(repo.save_placeholder_for_attempt(&v, &parts(&v), None, &[], Some((task_id, 1)))?);
    assert!(!repo.save_placeholder_for_attempt(&v, &parts(&v), None, &[], Some((task_id, 1)))?);
    assert!(repo.archive_for_attempt(
        &Archive {
            video: &v,
            part: &parts(&v)[1],
            transcript: &text(),
            collected_ms: 120,
            cover: None,
            snapshots: &[]
        },
        Some((task_id, 1))
    )?);
    repo.anchor_channel(id, day("2026-12-01"), 100)?;
    repo.finish_tracked_attempt(
        (task_id, 1),
        Some("123"),
        &result(AttemptStatus::Success, true),
        id,
        Some(day("2026-12-30")),
        None,
    )?;
    repo.finish_task(task_id, TaskStatus::Success, 200, None)?;
    let details = repo.details(task_id)?.unwrap();
    assert_eq!(details.task.added, 1);
    assert_eq!(details.task.placeholders_added, 1);
    assert_eq!(details.attempts[0].result.added, 1);
    assert_eq!(details.attempts[0].result.placeholders_added, 1);
    assert_eq!(details.attempts[0].restrictions, [event]);
    assert_eq!(details.task.status, TaskStatus::Success);
    assert_eq!(repo.history()?.len(), 1);
    assert!(repo.begin_attempt(task_id, 1).is_err());
    assert!(repo
        .finish_task(task_id, TaskStatus::Failed, 210, None)
        .is_err());
    Ok(())
}

#[test]
fn interrupted_tasks_resume_the_same_slot_and_failed_history_is_not_overwritten() -> ImportResult<()>
{
    let dir = tempdir()?;
    let data = dir.path();
    let repo = Bilibili::open(data)?;
    let id = follow(data, Platform::Bilibili, "123", true)?;
    let (t, _) = repo.start_task(&task(TaskTrigger::Scheduled, Some(90)), &[target(id)])?;
    repo.begin_attempt(t, 1)?;
    assert_eq!(repo.recover(true)?, 0);
    assert_eq!(repo.recover(false)?, 1);
    assert!(repo.resume_scheduled(t)?);
    assert!(!repo.resume_scheduled(t)?);
    let details = repo.details(t)?.unwrap();
    assert_eq!(details.attempts.len(), 2);
    assert_eq!(
        details.attempts[0].result.status,
        AttemptStatus::Interrupted
    );
    repo.begin_attempt(t, 2)?;
    repo.finish_attempt(t, 2, Some("123"), &result(AttemptStatus::Failed, false))?;
    repo.finish_task(t, TaskStatus::Failed, 200, Some("失败"))?;
    let retry = NewTask {
        trigger: TaskTrigger::Retry,
        source_task_id: Some(t),
        planned_ms: None,
        ..task(TaskTrigger::Manual, None)
    };
    let (r, _) = repo.start_task(&retry, &[target(id)])?;
    repo.begin_attempt(r, 1)?;
    repo.anchor_channel(id, day("2026-12-01"), 200)?;
    repo.finish_tracked_attempt(
        (r, 1),
        Some("123"),
        &result(AttemptStatus::Success, true),
        id,
        Some(day("2026-12-30")),
        None,
    )?;
    repo.finish_task(r, TaskStatus::Success, 300, None)?;
    assert_eq!(repo.task(t)?.unwrap().status, TaskStatus::Failed);
    assert_eq!(repo.task(t)?.unwrap().unresolved, 0);
    assert!(repo.task(t)?.unwrap().resolved);
    assert!(repo.task(999)?.is_none());
    assert!(repo.details(999)?.is_none());
    Ok(())
}

#[test]
fn transcript_attempt_resolution_checks_the_requested_part_not_placeholder() -> ImportResult<()> {
    let dir = tempdir()?;
    let repo = Bilibili::open(dir.path())?;
    let v = video(BV, 3);
    repo.save_placeholder(&v, &parts(&v), None, &[])?;
    let target = AttemptTarget {
        stage: AttemptStage::Transcript,
        account_id: None,
        channel_id: Some("123".into()),
        video_id: Some(format!("{BV}_p2")),
        name: "分集".into(),
        window: None,
        automatic_retry: false,
    };
    let (t, _) = repo.start_task(
        &NewTask {
            kind: TaskKind::Part,
            ..task(TaskTrigger::Manual, None)
        },
        &[target],
    )?;
    repo.begin_attempt(t, 1)?;
    repo.finish_attempt(t, 1, Some("123"), &result(AttemptStatus::Failed, false))?;
    repo.finish_task(t, TaskStatus::Failed, 200, None)?;
    assert_eq!(repo.task(t)?.unwrap().unresolved, 1);
    archive(&repo, &v, 1)?;
    assert_eq!(repo.task(t)?.unwrap().unresolved, 1);
    archive(&repo, &v, 2)?;
    assert_eq!(repo.task(t)?.unwrap().unresolved, 0);
    Ok(())
}

#[test]
fn unfollowed_profile_refresh_updates_names_search_and_keeps_avatar() -> ImportResult<()> {
    let dir = tempdir()?;
    let repo = Bilibili::open(dir.path())?;
    let v = video(BV, 1);
    archive(&repo, &v, 1)?;
    let mut profile = ChannelProfile {
        channel_id: "123".into(),
        name: "李四".into(),
        avatar_data_url: Some("data:image/png;base64,AA==".into()),
    };
    repo.save_profile(&profile)?;
    profile.name = "王五".into();
    profile.avatar_data_url = None;
    repo.save_profile(&profile)?;
    assert_eq!(
        repo.profile("123")?.unwrap().avatar_data_url.as_deref(),
        Some("data:image/png;base64,AA==")
    );
    for keyword in ["王五", "wangwu", "ww"] {
        let q = ListQuery {
            keyword: Some(keyword.into()),
            ..Default::default()
        };
        assert_eq!(repo.list_cards(&q)?[0].video.channel_name, "王五");
        assert_eq!(repo.list(&q)?.len(), 1);
    }
    assert!(Accounts::open(dir.path())?.list()?.is_empty());
    let mut renamed = v;
    renamed.title = "新标题".into();
    assert!(!archive(&repo, &renamed, 1)?);
    assert_eq!(
        repo.list(&ListQuery {
            keyword: Some("新标题".into()),
            ..Default::default()
        })?
        .len(),
        1
    );
    assert!(repo
        .list(&ListQuery {
            keyword: Some("编程教程".into()),
            ..Default::default()
        })?
        .is_empty());
    Ok(())
}

#[test]
fn schema_checks_and_cascades_reject_invalid_parts_metrics_and_tasks() -> ImportResult<()> {
    let dir = tempdir()?;
    let repo = Bilibili::open(dir.path())?;
    archive(&repo, &video(BV, 1), 1)?;
    for sql in [
        "UPDATE bilibili_video_parts SET part=0",
        "UPDATE bilibili_video_parts SET video_id='wrong'",
        "UPDATE bilibili_video_parts SET transcript=NULL",
        "UPDATE bilibili_video_parts SET transcript='  '",
        "UPDATE bilibili_video_parts SET segments='{}'",
        "UPDATE bilibili_videos SET part_count=0",
        "UPDATE bilibili_videos SET published_date='2026-02-30'",
        "UPDATE bilibili_metrics SET views=-1",
        "UPDATE bilibili_metrics SET observed_date=NULL",
        "INSERT INTO bilibili_tasks(kind,trigger,started_ms,status) VALUES('bad','manual',1,'running')",
        "INSERT INTO bilibili_tasks(kind,trigger,started_ms,status) VALUES('link','retry',1,'running')",
    ] {assert!(repo.0.execute(sql,[]).is_err(),"{sql}");}
    repo.0
        .execute("DELETE FROM bilibili_videos WHERE bvid=?1", [BV])?;
    assert!(repo.list(&Default::default())?.is_empty());
    assert_eq!(
        repo.0
            .query_row("SELECT count(*) FROM bilibili_metrics", [], |r| r
                .get::<_, i64>(0))?,
        0
    );
    for table in [
        "bilibili_channel_sync",
        "bilibili_metrics",
        "bilibili_video_parts",
        "bilibili_tasks",
        "bilibili_attempts",
    ] {
        let mut stmt = repo
            .0
            .prepare(&format!("PRAGMA foreign_key_list({table})"))?;
        for action in stmt.query_map([], |r| r.get::<_, String>(6))? {
            assert_eq!(action?, "CASCADE", "{table}");
        }
    }
    let target = AttemptTarget {
        stage: AttemptStage::Transcript,
        account_id: None,
        channel_id: None,
        video_id: Some(BV.into()),
        name: "稿件".into(),
        window: None,
        automatic_retry: false,
    };
    let (task_id, _) = repo.start_task(
        &NewTask {
            kind: TaskKind::Link,
            ..task(TaskTrigger::Manual, None)
        },
        &[target],
    )?;
    repo.0
        .execute("DELETE FROM bilibili_tasks WHERE id=?1", [task_id])?;
    assert_eq!(
        repo.0
            .query_row("SELECT count(*) FROM bilibili_attempts", [], |r| r
                .get::<_, i64>(0))?,
        0
    );
    assert!(!repo.0.prepare("PRAGMA foreign_key_check")?.exists([])?);
    assert_eq!(
        repo.0
            .query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))?,
        "ok"
    );
    Ok(())
}
