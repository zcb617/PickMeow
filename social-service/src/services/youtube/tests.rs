mod ytd;

use super::*;
use crate::{
    models::{
        batch::TaskStatus,
        youtube::{
            ListQuery, MetricSnapshot, Metrics, TaskStatus as StoredStatus, Transcript,
            TranscriptSegment, TranscriptWordOffset, Video,
        },
    },
    services::account,
};
use std::cell::Cell;

const VIDEO: &str = "aBcDeFgHiJ1";
const CHANNEL: &str = "UC0123456789012345678901";

fn insert_video(data: &Path) -> ImportResult<()> {
    let video = Video {
        id: VIDEO.into(),
        channel_id: CHANNEL.into(),
        channel_handle_key: Some("demo".into()),
        channel_name: "频道".into(),
        title: "标题".into(),
        url: format!("https://www.youtube.com/watch?v={VIDEO}"),
        published_date: "2026-01-05".into(),
        duration_ms: None,
    };
    let transcript = Transcript {
        text: "  保留逐字稿检索词  ".into(),
        language: Some("zh".into()),
        segments: vec![TranscriptSegment {
            start_ms: Some(120),
            end_ms: Some(350),
            text: "检索词".into(),
            append: true,
            offsets: vec![TranscriptWordOffset {
                offset_ms: 30,
                text: "词".into(),
            }],
        }],
    };
    let first = MetricSnapshot {
        observed_ms: 3_000,
        planned_ms: None,
        observed_date: None,
        values: Metrics {
            views: Some(0),
            likes: None,
            comments: Some(2),
        },
    };
    assert!(Youtube::open(data)?.archive(&video, &transcript, None, &[first])?);
    Ok(())
}

#[tokio::test]
async fn existing_unfollowed_link_is_local_and_repeatable() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    insert_video(data)?;
    let notifications = Cell::new(0);
    for url in [
        format!("https://youtu.be/{VIDEO}"),
        format!("https://www.youtube.com/watch?v={VIDEO}"),
    ] {
        let result = run(data, Job::Link(url), || {
            notifications.set(notifications.get() + 1)
        })
        .await?;
        assert!(matches!(result, ManualResult::Youtube {
            status: TaskStatus::Success, video_id: Some(id), existing: Some(true), ..
        } if id == VIDEO));
    }
    assert!(notifications.get() >= 4);
    assert!(account::list(data)?.is_empty());
    let history = history(data)?;
    assert_eq!(history.len(), 2);
    assert!(history
        .iter()
        .all(|task| task.status == StoredStatus::Success && task.added == 0));
    assert_eq!(metric_history(data, VIDEO)?.snapshots.len(), 1);
    assert!(run(
        data,
        Job::Link(format!("https://www.youtube.com/shorts/{VIDEO}")),
        || {}
    )
    .await
    .is_err());
    assert_eq!(super::history(data)?.len(), 2);
    Ok(())
}

#[test]
fn library_reads_original_transcript_and_partial_metric_history() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    insert_video(data)?;
    let query = ListQuery {
        keyword: Some("逐字稿检索词".into()),
        channel_id: Some(CHANNEL.into()),
        from_date: Some("2026-01-05".into()),
        to_date: Some("2026-01-05".into()),
        ..Default::default()
    };
    assert_eq!(list(data, &query)?[0].video.id, VIDEO);
    let archived = detail(data, VIDEO)?;
    assert_eq!(archived.transcript.text, "  保留逐字稿检索词  ");
    assert_eq!(archived.transcript.segments[0].offsets[0].offset_ms, 30);
    assert!(cover(data, VIDEO)?.is_none());
    assert!(detail(data, "missing").is_err());
    let newer = MetricSnapshot {
        observed_ms: 4_000,
        planned_ms: Some(3_500),
        observed_date: Some(date::parse("2026-01-06")?),
        values: Metrics {
            views: None,
            likes: Some(1),
            comments: None,
        },
    };
    Youtube::open(data)?.save_metrics(VIDEO, &newer)?;
    let history = metric_history(data, VIDEO)?;
    assert_eq!(history.snapshots[0], newer);
    let views = history.latest.views.unwrap();
    assert_eq!((views.count, views.observed_ms), (0, 3_000));
    assert_eq!(history.latest.likes.unwrap().observed_ms, 4_000);
    Ok(())
}

#[test]
fn scheduled_unclaimed_slot_reuses_the_same_frozen_window_and_keeps_other_accounts_independent(
) -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let a = account::follow_with_youtube(data, "https://youtube.com/@First", "", "", Some(true))?;
    let day = date::local_day(now_ms())?;
    let day_start = |offset| -> ImportResult<i64> {
        date::local_boundary(day.checked_add_days(chrono::Days::new(offset)).unwrap())
    };
    let started = day_start(2)? + 10_000;
    let slot = started - 5_000;
    let prepare = |started, slot| -> ImportResult<Prepared> {
        prepare_scheduled(data, try_lease(data)?.unwrap(), started, slot)?
            .ok_or_else(|| "未能领取测试定时任务".into())
    };
    let first = prepare(started, slot)?;
    let original = history(data)?.remove(0);
    let original_window = details(data, original.id)?.attempts[0]
        .target
        .window
        .unwrap();
    assert_eq!(original_window.to_date, date::local_day(started)?);
    assert_eq!(
        date::local_day(started)?
            .signed_duration_since(original_window.from_date)
            .num_days(),
        89
    );
    // No second client can recover a task while the first client is still holding its lease.
    assert!(try_lease(data)?.is_none());
    recover(data)?;
    assert_eq!(history(data)?[0].status, StoredStatus::Running);
    first.abandon(data)?;

    let second = prepare(day_start(3)? + 10_000, slot)?;
    let reclaimed = details(data, original.id)?;
    assert_eq!(history(data)?.len(), 1);
    assert_eq!(
        reclaimed.attempts.last().unwrap().target.window,
        Some(original_window)
    );
    second.abandon(data)?;

    let b = account::follow_with_youtube(data, "https://youtube.com/@Second", "", "", Some(true))?;
    let later = day_start(4)? + 10_000;
    let third = prepare(later, later - 10_000)?;
    let latest = details(data, history(data)?[0].id)?;
    let windows = latest
        .attempts
        .iter()
        .filter_map(|attempt| attempt.target.account_id.zip(attempt.target.window))
        .map(|(id, window)| (id, window.from_date, window.to_date))
        .collect::<Vec<_>>();
    assert_eq!(
        windows,
        [
            (a, original_window.from_date, date::local_day(later)?),
            (
                b,
                date::recent_window(90, later)?.from_date,
                date::local_day(later)?
            )
        ]
    );
    third.abandon(data)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn scheduled_progress_dates_survive_local_timezone_change() -> ImportResult<()> {
    let date = date::parse("2090-12-20")?;
    let utc = date
        .and_hms_opt(23, 30, 0)
        .unwrap()
        .and_utc()
        .timestamp_millis();
    if let Some(data) =
        std::env::var_os("SOCIAL_YOUTUBE_TIMEZONE_TEST").map(std::path::PathBuf::from)
    {
        let store = Youtube::open(&data)?;
        let prepare = |start| -> ImportResult<Prepared> {
            Ok(prepare_scheduled(&data, try_lease(&data)?.unwrap(), start, start - 1000)?.unwrap())
        };
        let start = date::before(date, 89)?;
        if std::env::var("TZ")? == "UTC" {
            assert_eq!(date::local_day(utc)?, date);
            for handle in ["Completed", "Failed"] {
                account::follow_with_youtube(
                    &data,
                    &format!("https://youtube.com/@{handle}"),
                    handle,
                    "",
                    Some(true),
                )?;
            }
            let prepared = prepare(utc)?;
            let tasks = history(&data)?;
            let task = details(&data, tasks[0].id)?;
            assert_eq!(task.attempts[0].target.window.unwrap().from_date, start);
            store.finish_channel(
                task.attempts[0].target.account_id.unwrap(),
                Some(date),
                None,
            )?;
            store.finish_channel(
                task.attempts[1].target.account_id.unwrap(),
                None,
                Some("测试失败"),
            )?;
            prepared.abandon(&data)?;
        } else {
            let later = utc + 60_000;
            let tomorrow = date.succ_opt().unwrap();
            assert_eq!(date::local_day(later)?, tomorrow);
            let prepared = prepare(later)?;
            let tasks = history(&data)?;
            let recent = details(&data, tasks[0].id)?;
            let original = details(&data, tasks[1].id)?;
            let windows = |task: crate::models::youtube::TaskDetails| {
                task.attempts
                    .into_iter()
                    .map(|attempt| {
                        let window = attempt.target.window.unwrap();
                        (attempt.target.name, window.from_date, window.to_date)
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                windows(original),
                [
                    ("Completed".into(), start, date),
                    ("Failed".into(), start, date)
                ]
            );
            assert_eq!(
                windows(recent),
                [
                    ("Completed".into(), date, tomorrow),
                    ("Failed".into(), start, tomorrow)
                ]
            );
            prepared.abandon(&data)?;
        }
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    for tz in ["UTC", "Asia/Shanghai"] {
        let output = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "services::youtube::tests::scheduled_progress_dates_survive_local_timezone_change",
                "--nocapture",
            ])
            .env("SOCIAL_YOUTUBE_TIMEZONE_TEST", dir.path())
            .env("TZ", tz)
            .output()?;
        assert!(
            output.status.success(),
            "{tz}: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
    }
    Ok(())
}

#[test]
fn favorites_count_is_independent_of_filters_and_unfavorite_keeps_material() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    insert_video(data)?;
    let mut query = ListQuery {
        favorites_only: true,
        ..Default::default()
    };
    assert!(list(data, &query)?.is_empty());
    assert!(set_favorite(data, "missing", true).is_err());
    set_favorite(data, VIDEO, true)?;
    set_favorite(data, VIDEO, true)?;
    assert_eq!(favorite_count(data)?, 1);
    assert!(detail(data, VIDEO)?.summary.favorite);
    assert_eq!(list(data, &query)?[0].video.id, VIDEO);
    query.keyword = Some("不匹配的词".into());
    assert!(list(data, &query)?.is_empty());
    assert_eq!(favorite_count(data)?, 1);
    assert_eq!(metric_history(data, VIDEO)?.snapshots.len(), 1);

    set_favorite(data, VIDEO, false)?;
    set_favorite(data, VIDEO, false)?;
    assert_eq!(favorite_count(data)?, 0);
    assert_eq!(list(data, &ListQuery::default())?.len(), 1);
    assert!(!detail(data, VIDEO)?.summary.favorite);
    assert_eq!(metric_history(data, VIDEO)?.snapshots.len(), 1);
    Ok(())
}
