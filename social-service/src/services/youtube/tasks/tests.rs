use super::*;
use crate::models::youtube::{AttemptResult, VideoFailure};

#[tokio::test]
async fn scheduled_queue_skips_unfollowed_and_paused_channels() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let first =
        account::follow_with_youtube(data, "https://youtube.com/@First", "", "", Some(true))?;
    let second =
        account::follow_with_youtube(data, "https://youtube.com/@Second", "", "", Some(true))?;
    let started = date::local_boundary(date::parse("2090-12-20")?)?;
    let prepared =
        prepare_scheduled(data, try_lease(data)?.unwrap(), started, started - 1)?.unwrap();
    let id = prepared.id;
    account::unfollow(data, first)?;
    account::set_collection_enabled(data, second, false)?;
    run(data, Job::Scheduled(prepared), || {}).await?;
    let task = details(data, id)?;
    assert_eq!(task.task.unresolved, 0);
    assert_eq!(task.attempts.len(), 2);
    assert!(task
        .attempts
        .iter()
        .all(|a| a.result.status == AttemptStatus::Skipped));
    assert_eq!(task.task.status, TaskStatus::Skipped);
    for account in [first, second] {
        let original = task.attempts[0].target.window.unwrap();
        assert_eq!(
            Youtube::open(data)?.anchor_channel(account, original.to_date, started)?,
            original.from_date
        );
    }
    Ok(())
}

#[test]
fn history_retry_targets_the_channel_for_both_scan_and_transcript_failures() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let account = account::follow(data, "https://youtube.com/@Demo", "", "")?;
    let followed = account::youtube_channels(data, Some(&[account]))?.remove(0);
    let channel_id = "UC0123456789012345678901";
    account::bind_youtube_channel(data, account, channel_id)?;
    let original_window = Window {
        from_date: date::parse("2026-12-01")?,
        to_date: date::parse("2026-12-10")?,
    };
    let create = |window: Window, attempt: AttemptResult| -> ImportResult<i64> {
        let target = channel_target(data, &followed, window)?;
        let id = new_task(data, TaskKind::Channels, None, 1_000, &[target])?;
        let store = Youtube::open(data)?;
        store.begin_attempt(id, 1)?;
        store.finish_attempt(id, 1, Some(channel_id), &attempt)?;
        let status = match attempt.status {
            AttemptStatus::Success => TaskStatus::Success,
            AttemptStatus::Partial => TaskStatus::Partial,
            _ => TaskStatus::Failed,
        };
        store.finish_task(id, status, 1_001, None)?;
        Ok(id)
    };
    let incomplete = create(
        original_window,
        execute::result(false, vec![], Some("列表未覆盖".into()), false),
    )?;
    let failed_video = "aBcDeFgHiJ1";
    let missing = create(
        original_window,
        execute::result(
            true,
            vec![VideoFailure {
                video_id: failed_video.into(),
                reason: "未取得逐字稿".into(),
            }],
            None,
            true,
        ),
    )?;
    for task in [incomplete, missing] {
        let attempts = details(data, task)?.attempts;
        let targets = channel_repairs(&attempts);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].account_id, Some(account));
        assert!(!targets[0].automatic_retry);
    }
    Ok(())
}
