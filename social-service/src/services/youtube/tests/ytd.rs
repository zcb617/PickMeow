#![cfg(unix)]

use super::*;
use crate::models::youtube::{AttemptStage, AttemptStatus, Window};
use serde_json::Value;
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

const FIXTURE: &str = r#"#!/usr/bin/python3
from datetime import date as calendar_date, timedelta
import json, os, pathlib, signal, sys, time

root = pathlib.Path(__file__).parent
mode = os.environ['SOCIAL_YTD_FIXTURE']
a = sys.argv[1:]
assert a[-1] == '--json'
if a[:2] == ['po-token', 'serve']:
    if mode == 'po-token-fail':
        print(json.dumps({'ok': False, 'error': {'code': 'MISSING_DEPENDENCY', 'message': '缺少 Node.js 22+'}}))
        sys.exit(3)
    ready = pathlib.Path(a[a.index('--ready-file') + 1])
    with (root / 'po-token.log').open('a') as file:
        file.write('start\n')
    stopped = False
    def on_term(*_):
        global stopped
        stopped = True
    signal.signal(signal.SIGTERM, on_term)
    ready.write_text(json.dumps({'url': 'http://127.0.0.1:45888', 'port': 45888}))
    while not stopped:
        time.sleep(0.02)
    with (root / 'po-token.log').open('a') as file:
        file.write('stop\n')
    print(json.dumps({'ok': True, 'data': {'stopped': True}}))
    sys.exit(0)
action, url = a[:2]
if mode == 'po-token':
    cookies = root / '登录 cookies.txt'
    assert a[-3:-1] == ['--cookies', str(cookies)], a
    assert cookies.read_text() == ('updated' if os.environ['PO_TOKEN_ENABLED'] == 'true' else 'initial')
    del a[-3:-1]
video = url[-11:]
log = root / 'calls.jsonl'
previous = [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []
with log.open('a') as file:
    file.write(json.dumps([action, video]) + '\n')
with (root / 'po-token-env.jsonl').open('a') as file:
    file.write(json.dumps([action, os.environ.get('PO_TOKEN_ENABLED'), os.environ.get('PO_TOKEN_PROVIDER_URL')]) + '\n')

def error(detail, message=''):
    print(json.dumps({'ok': False, 'error': {'code': 'EXECUTION_FAILED', 'detail': detail, 'message': message}}))
    sys.exit(1)

channel = 'UC0123456789012345678901'
first = 'aBcDeFgHiJ1'
second = 'aBcDeFgHiJ2'
watch = 'https://www.youtube.com/watch?v='
normal_next_slot = mode == 'scan-normal-next-slot'
scan_retry = mode.startswith('scan-retry') or normal_next_slot
pair = mode in ('control', 'restricted', 'stop-restricted', 'private')
archived_review = mode == 'scan-archived-review'
date = '2090-12-20' if scan_retry or mode.startswith('retry') or pair or mode == 'metrics-fail' or archived_review else '2026-01-05'
if mode in ('retry-fail', 'scan-retry-history'):
    date = (root / 'published-date').read_text()
history_progress = mode.startswith('history-progress-')
if history_progress:
    day = calendar_date.fromisoformat((root / 'published-date').read_text())
    stage = (root / 'stage').read_text()
    date = (day - timedelta(days=1) if video == first else day).isoformat()
if action == 'channel':
    assert a[2:] == ['--json']
    data = {'channelId': channel, 'channelName': '合成频道'}
elif action == 'list':
    assert url == 'https://www.youtube.com/@Demo/videos'
    assert a[2:] == ['--limit', '10', '--json']
    lists = sum(p[0] == 'list' for p in previous)
    absent = (mode.endswith('unlisted') and lists > 0) or (normal_next_slot and lists >= 2)
    ids = [] if absent else [first]
    if scan_retry or pair:
        ids.append(second)
    if history_progress and stage != 'older':
        ids = [second, first]
    if archived_review:
        ids = [second, first, 'aBcDeFgHiJ3', 'aBcDeFgHiJ4']
    entries = [{'id': id, 'url': watch+id} for id in ids]
    data = {'url': url, 'count': len(entries), 'entries': entries}
elif action == 'info':
    assert a[2:] == ['--json'] and url == watch+video
    if mode == 'restricted' and video == second and [action, video] not in previous:
        error(None, '获取视频信息失败: HTTP Error 429: Too Many Requests')
    if mode == 'private':
        error(None, 'Private video. Sign in' if video == first else 'Join this channel to get access to members-only content')
    if mode == 'link' and video == first:
        error('subtitle_restricted')
    data = {'id': video, 'channel_id': channel, 'channel': '合成频道', 'title': '合成标题',
            'uploader_id': '@dEmO',
            'webpage_url': url, 'upload_date': date.replace('-', ''), 'live_status': 'not_live', 'like_count': 0}
    if mode == 'metrics-fail' and [action, video] in previous:
        data.pop('like_count')
    if scan_retry and video == first:
        earlier = previous.count([action, video])
        if normal_next_slot and earlier < 2:
            error('metadata_timeout')
        elif mode == 'scan-retry-history' and earlier < 2:
            data.pop('upload_date')
        elif earlier == 0:
            error('metadata_timeout')
        elif mode == 'scan-retry-outside':
            data['upload_date'] = '20900901'
        elif mode == 'scan-retry-unsupported':
            data['live_status'] = 'was_live'
        elif mode == 'scan-retry-conflict':
            data['channel_id'] = 'UCabcdefghijklmnopqrstuv'
else:
    assert action == 'download' and a[2:4] == ['--transcript-only', '-o'] and url == watch+video
    assert a[4] == os.environ['TMPDIR']
    with (root / 'devices.log').open('a') as file:
        file.write(' '.join(a[5:-1]) + '\n')
    if mode in ('restricted', 'stop-restricted') and video == second and previous.count([action, video]) < 4:
        error('audio_restricted', '平台限制了访问，无法下载纯音频。')
    if mode.startswith('retry') and previous.count([action, video]) < (2 if mode == 'retry-fail' else 1):
        error('metadata_timeout')
    if mode == 'link' and video not in (first, second):
        if video == 'aBcDeFgHiJ4' and [action, video] not in previous:
            error('metadata_timeout')
        error('unsupported_video')
    if history_progress and (stage != 'repair' or (mode.endswith('-fail') and video == second)):
        error('metadata_timeout')
    data = {'videoId': video, 'channelId': channel, 'channelName': '合成频道', 'title': '合成标题',
            'url': url, 'publishedDate': date, 'observedMs': 3817411260000,
            'source': 'whisper', 'language': 'zh', 'text': '合成逐字稿', 'viewCount': 12,
            'segments': [{'text': '合成逐字稿', 'startMs': 0, 'endMs': 1000}]}
print(json.dumps({'ok': True, 'data': data}))
"#;

fn isolated_ytd(name: &str, mode: &str) -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let ytd = dir.path().join("ytd");
    fs::write(&ytd, FIXTURE)?;
    fs::set_permissions(&ytd, fs::Permissions::from_mode(0o700))?;
    let output = Command::new(std::env::current_exe()?)
        .args(["--exact", name.split_once("::").unwrap().1, "--nocapture"])
        .env("PATH", dir.path())
        .env("TZ", "UTC")
        .env("SOCIAL_YTD_FIXTURE", mode)
        .env("SOCIAL_YTD_FIXTURE_DIR", dir.path())
        .output()?;
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
    Ok(())
}

fn enable_before_fixture_slots(data: &Path, account: i64) -> ImportResult<()> {
    // The test replays dated slots for a channel that was already enabled before them.
    crate::db::open(data)?.execute(
        "UPDATE followed_accounts SET youtube_enabled_ms=0 WHERE id=?1",
        [account],
    )?;
    Ok(())
}

fn calls(root: &Path) -> ImportResult<Vec<Value>> {
    Ok(fs::read_to_string(root.join("calls.jsonl"))?
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?)
}

#[tokio::test]
async fn link_lets_ytd_fallback_before_optional_info_and_reuses_verified_channel_metadata(
) -> ImportResult<()> {
    let Some(root) = std::env::var_os("SOCIAL_YTD_FIXTURE_DIR").map(std::path::PathBuf::from)
    else {
        return isolated_ytd(concat!(module_path!(), "::link_lets_ytd_fallback_before_optional_info_and_reuses_verified_channel_metadata"), "link");
    };
    let data = &root.join("data");
    let collect = |id| run(data, Job::Link(format!("https://youtu.be/{id}")), || {});
    let id2 = "aBcDeFgHiJ2";
    let denied = "aBcDeFgHiJ3";
    assert!(matches!(
        collect(VIDEO).await?,
        ManualResult::Youtube {
            status: TaskStatus::Success,
            existing: Some(false),
            ..
        }
    ));
    assert!(account::list(data)?.is_empty());
    assert_eq!(detail(data, VIDEO)?.transcript.text, "合成逐字稿");
    assert!(detail(data, VIDEO)?
        .summary
        .video
        .channel_handle_key
        .is_none());
    let account = account::follow(data, "https://youtube.com/@Demo", "", "")?;
    assert!(followed_channel_id(data, account)?.is_none());
    assert!(matches!(
        collect(id2).await?,
        ManualResult::Youtube {
            status: TaskStatus::Success,
            ..
        }
    ));
    let verified = followed_channel_id(data, account)?.unwrap();
    assert_eq!(verified, CHANNEL);
    assert_eq!(
        list(
            data,
            &ListQuery {
                channel_id: Some(verified),
                ..Default::default()
            }
        )?
        .len(),
        2
    );
    let selected = metric_history(data, id2)?;
    assert_eq!(selected.snapshots.len(), 2);
    assert_eq!(selected.latest.views.unwrap().count, 12);
    assert_eq!(selected.latest.likes.unwrap().count, 0);
    assert_ne!(
        selected.snapshots[0].observed_ms,
        selected.snapshots[1].observed_ms
    );
    assert!(matches!(
        collect(VIDEO).await?,
        ManualResult::Youtube {
            existing: Some(true),
            ..
        }
    ));
    let ManualResult::Youtube {
        task_id, status, ..
    } = collect(denied).await?
    else {
        panic!("应返回不支持的视频任务结果");
    };
    assert_eq!(status, TaskStatus::Skipped);
    let skipped = details(data, task_id)?;
    assert_eq!(skipped.task.status, StoredStatus::Skipped);
    assert_eq!(skipped.task.unresolved, 0);
    assert_eq!(skipped.task.added, 0);
    assert_eq!(skipped.attempts[0].result.status, AttemptStatus::Skipped);
    assert!(skipped
        .task
        .error
        .as_deref()
        .is_some_and(|text| text.contains("仅支持普通视频")));
    assert!(!Youtube::open(data)?.contains(denied)?);
    assert!(run(data, Job::Retry(task_id), || {}).await.is_err());

    let later_excluded = "aBcDeFgHiJ4";
    let ManualResult::Youtube {
        task_id: original_id,
        status,
        ..
    } = collect(later_excluded).await?
    else {
        panic!("应返回普通失败任务");
    };
    assert_eq!(status, TaskStatus::Failed);
    let before = details(data, original_id)?;
    assert_eq!(before.task.unresolved, 1);
    assert!(matches!(
        run(data, Job::Retry(original_id), || {}).await?,
        ManualResult::Youtube {
            status: TaskStatus::Skipped,
            ..
        }
    ));
    let after = details(data, original_id)?;
    assert_eq!(after.task.unresolved, 0);
    assert_eq!(after.task.status, StoredStatus::Failed);
    assert_eq!(after.attempts[0].result, before.attempts[0].result);
    assert!(!Youtube::open(data)?.contains(later_excluded)?);
    assert!(run(data, Job::Retry(original_id), || {}).await.is_err());
    assert_eq!(
        calls(&root)?,
        [
            serde_json::json!(["download", VIDEO]),
            serde_json::json!(["info", VIDEO]),
            serde_json::json!(["download", id2]),
            serde_json::json!(["info", id2]),
            serde_json::json!(["download", denied]),
            serde_json::json!(["download", later_excluded]),
            serde_json::json!(["download", later_excluded]),
        ]
    );
    Ok(())
}

#[tokio::test]
async fn channel_retry_only_processes_listed_videos_and_reuses_successful_info() -> ImportResult<()>
{
    let Some(root) = std::env::var_os("SOCIAL_YTD_FIXTURE_DIR").map(std::path::PathBuf::from)
    else {
        let name = concat!(
            module_path!(),
            "::channel_retry_only_processes_listed_videos_and_reuses_successful_info"
        );
        isolated_ytd(name, "retry-ok")?;
        isolated_ytd(name, "retry-unlisted")?;
        return isolated_ytd(name, "retry-fail");
    };
    let data = &root.join("data");
    let mode = std::env::var("SOCIAL_YTD_FIXTURE")?;
    let fails = mode == "retry-fail";
    let account =
        account::follow_with_youtube(data, "https://youtube.com/@Demo", "", "", Some(true))?;
    let day = if fails {
        enable_before_fixture_slots(data, account)?;
        let yesterday = date::before(date::local_day(now_ms())?, 1)?;
        fs::write(root.join("published-date"), yesterday.to_string())?;
        yesterday
    } else {
        date::parse("2090-12-20")?
    };
    let started = date::local_boundary(day)? + 120_000;
    let slot = started - 60_000;
    let prepared = prepare_scheduled(data, try_lease(data)?.unwrap(), started, slot)?.unwrap();
    run(data, Job::Scheduled(prepared), || {}).await?;
    let task = &history(data)?[0];
    let original = details(data, task.id)?;
    let attempts = original
        .attempts
        .iter()
        .filter(|a| a.target.stage == AttemptStage::Channel)
        .collect::<Vec<_>>();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0].result.failures[0].video_id, VIDEO);
    assert!(attempts[1].target.automatic_retry);
    assert_eq!(attempts[0].target.window, attempts[1].target.window);
    assert_eq!(task.unresolved, u32::from(fails));
    let initial = attempts[0].target.window.unwrap().from_date;
    let next_start = if fails { initial } else { day };
    assert_eq!(
        Youtube::open(data)?.anchor_channel(account, day, started + 1)?,
        next_start
    );
    if fails {
        assert_eq!(task.status, StoredStatus::Failed);
        assert_eq!(attempts[1].result.failures[0].video_id, VIDEO);
    } else if mode == "retry-unlisted" {
        assert_eq!(task.status, StoredStatus::Success);
        assert_eq!(task.added, 0);
        assert!(!Youtube::open(data)?.contains(VIDEO)?);
    } else {
        assert_eq!(task.status, StoredStatus::Success);
        assert_eq!(task.added, 1);
        let metrics = metric_history(data, VIDEO)?;
        assert_eq!(metrics.snapshots.len(), 2);
        assert_eq!(
            metrics
                .snapshots
                .iter()
                .filter(|m| m.planned_ms == Some(slot))
                .count(),
            1
        );
        assert_eq!(metrics.latest.likes.unwrap().count, 0);
    }
    let mut expected = vec!["list", "info", "download", "list"];
    if mode != "retry-unlisted" {
        expected.push("download");
    }
    if fails {
        run(data, Job::Retry(task.id), || {}).await?;
        expected.extend(["list", "info", "download"]);
        assert!(Youtube::open(data)?.contains(VIDEO)?);
        assert_eq!(details(data, task.id)?.task.unresolved, 0);
        assert_eq!(
            Youtube::open(data)?.anchor_channel(account, day, started + 2)?,
            date::local_day(now_ms())?
        );
    }
    assert_eq!(
        calls(&root)?
            .iter()
            .map(|c| c[0].as_str().unwrap())
            .collect::<Vec<_>>(),
        expected
    );
    Ok(())
}

#[tokio::test]
async fn channel_retry_queries_only_listed_failures_and_keeps_original_history() -> ImportResult<()>
{
    let Some(root) = std::env::var_os("SOCIAL_YTD_FIXTURE_DIR").map(std::path::PathBuf::from)
    else {
        let name = concat!(
            module_path!(),
            "::channel_retry_queries_only_listed_failures_and_keeps_original_history"
        );
        for mode in [
            "scan-retry-recovered",
            "scan-retry-unlisted",
            "scan-retry-history",
            "scan-retry-outside",
            "scan-retry-unsupported",
            "scan-retry-conflict",
        ] {
            isolated_ytd(name, mode)?;
        }
        return Ok(());
    };
    let data = &root.join("data");
    let mode = std::env::var("SOCIAL_YTD_FIXTURE")?;
    let historical = mode == "scan-retry-history";
    let conflict = mode == "scan-retry-conflict";
    let blocked = historical || conflict;
    let archives_first = matches!(mode.as_str(), "scan-retry-recovered" | "scan-retry-history");
    let account =
        account::follow_with_youtube(data, "https://youtube.com/@Demo", "", "", Some(true))?;
    let day = if historical {
        enable_before_fixture_slots(data, account)?;
        let yesterday = date::before(date::local_day(now_ms())?, 1)?;
        fs::write(root.join("published-date"), yesterday.to_string())?;
        yesterday
    } else {
        date::parse("2090-12-20")?
    };
    let started = date::local_boundary(day)? + 120_000;
    let prepared =
        prepare_scheduled(data, try_lease(data)?.unwrap(), started, started - 60_000)?.unwrap();
    run(data, Job::Scheduled(prepared), || {}).await?;
    let task_id = history(data)?[0].id;
    let channel_attempts = |id| -> ImportResult<Vec<_>> {
        Ok(details(data, id)?
            .attempts
            .into_iter()
            .filter(|a| a.target.stage == AttemptStage::Channel)
            .collect())
    };
    let attempts = channel_attempts(task_id)?;
    assert_eq!(attempts.len(), 2);
    assert!(attempts[1].target.automatic_retry);
    let window = attempts[0].target.window.unwrap();
    assert_eq!(attempts[1].target.window, Some(window));
    assert_eq!(attempts[0].result.status, AttemptStatus::Partial);
    assert!(!attempts[0].result.complete_scan);
    assert_eq!(attempts[0].result.failures[0].video_id, VIDEO);
    assert_eq!(attempts[0].resolved, !blocked);
    assert_eq!(attempts[1].result.complete_scan, !blocked);
    assert_eq!(details(data, task_id)?.task.unresolved, u32::from(blocked));
    assert_eq!(
        Youtube::open(data)?.anchor_channel(account, day, started + 1)?,
        if blocked { window.from_date } else { day }
    );
    let second = "aBcDeFgHiJ2";
    assert!(Youtube::open(data)?.contains(second)?);
    assert_eq!(
        Youtube::open(data)?.contains(VIDEO)?,
        archives_first && !historical
    );

    if historical {
        assert_eq!(attempts[1].result.failures[0].video_id, VIDEO);
        assert!(attempts.iter().all(|a| !a.resolved));
        let ManualResult::Youtube {
            task_id: repaired, ..
        } = run(data, Job::Retry(task_id), || {}).await?
        else {
            panic!("应返回 YouTube 历史补采任务");
        };
        let repair = details(data, repaired)?;
        assert_eq!(repair.task.source_task_id, Some(task_id));
        assert_eq!(repair.task.status, StoredStatus::Success);
        let repaired_to = date::local_day(repair.task.started_ms)?;
        assert_eq!(
            repair.attempts[0].target.window,
            Some(Window {
                from_date: window.from_date,
                to_date: repaired_to,
            })
        );
        assert!(repair.attempts[0].result.complete_scan);
        assert!(Youtube::open(data)?.contains(VIDEO)?);
        assert_eq!(
            Youtube::open(data)?.anchor_channel(account, day, started + 1)?,
            repaired_to
        );
        assert_eq!(details(data, task_id)?.task.unresolved, 0);
        assert!(channel_attempts(task_id)?
            .iter()
            .all(|a| a.resolved && !a.result.failures.is_empty()));
    }

    let cli_calls = calls(&root)?;
    let lookups = |action| {
        cli_calls
            .iter()
            .filter(|call| call[0] == action)
            .map(|call| call[1].as_str().unwrap())
            .collect::<Vec<_>>()
    };
    let mut expected = vec![VIDEO, second];
    if mode != "scan-retry-unlisted" {
        expected.push(VIDEO);
    }
    if historical {
        // The manual retry reuses the already-archived second video without probing it again.
        expected.push(VIDEO);
    }
    assert_eq!(lookups("info"), expected);
    assert_eq!(
        lookups("download"),
        if archives_first {
            vec![second, VIDEO]
        } else {
            vec![second]
        }
    );
    Ok(())
}

#[tokio::test]
async fn history_retry_scans_through_today_and_only_resolves_after_success() -> ImportResult<()> {
    let Some(root) = std::env::var_os("SOCIAL_YTD_FIXTURE_DIR").map(std::path::PathBuf::from)
    else {
        let name = concat!(
            module_path!(),
            "::history_retry_scans_through_today_and_only_resolves_after_success"
        );
        isolated_ytd(name, "history-progress-ok")?;
        return isolated_ytd(name, "history-progress-fail");
    };
    let data = &root.join("data");
    let succeeds = std::env::var("SOCIAL_YTD_FIXTURE")? == "history-progress-ok";
    let today = date::local_day(now_ms())?;
    let yesterday = date::before(today, 1)?;
    let checkpoint = date::before(today, 2)?;
    fs::write(root.join("published-date"), today.to_string())?;
    let channel =
        account::follow_with_youtube(data, "https://youtube.com/@Demo", "", "", Some(true))?;
    enable_before_fixture_slots(data, channel)?;
    let store = Youtube::open(data)?;
    store.anchor_channel(channel, checkpoint, date::local_boundary(checkpoint)?)?;
    store.finish_channel(channel, Some(checkpoint), None)?;

    let mut originals = Vec::new();
    for (stage, day) in [("older", yesterday), ("later", today)] {
        fs::write(root.join("stage"), stage)?;
        let started = date::local_boundary(day)? + 120_000;
        let prepared =
            prepare_scheduled(data, try_lease(data)?.unwrap(), started, started - 60_000)?.unwrap();
        let ManualResult::Youtube { task_id, .. } =
            run(data, Job::Scheduled(prepared), || {}).await?
        else {
            panic!("应返回定时采集任务");
        };
        let original = details(data, task_id)?;
        assert_eq!(original.task.status, StoredStatus::Failed);
        assert_eq!(original.task.unresolved, 1);
        assert_eq!(original.attempts.len(), 2);
        assert_eq!(original.attempts[0].target.window.unwrap().to_date, day);
        originals.push(original);
    }

    // History retry does not need either scheduling switch or claim a new planned slot.
    account::set_collection_enabled(data, channel, false)?;
    fs::write(root.join("stage"), "repair")?;
    let earlier_id = originals[0].task.id;
    let later_id = originals[1].task.id;
    let ManualResult::Youtube { task_id, .. } = run(data, Job::Retry(earlier_id), || {}).await?
    else {
        panic!("应返回历史补采任务");
    };
    let repair = details(data, task_id)?;
    assert_eq!(repair.task.source_task_id, Some(earlier_id));
    assert_eq!(repair.task.planned_ms, None);
    assert_eq!(
        repair.attempts[0].target.window,
        Some(Window {
            from_date: checkpoint,
            to_date: today
        })
    );
    assert_eq!(
        repair.task.status,
        if succeeds {
            StoredStatus::Success
        } else {
            StoredStatus::Partial
        }
    );
    assert_eq!(repair.task.added, if succeeds { 2 } else { 1 });
    assert!(store.contains(VIDEO)?);
    assert_eq!(store.contains("aBcDeFgHiJ2")?, succeeds);
    assert_eq!(
        store.anchor_channel(channel, today, now_ms())?,
        if succeeds { today } else { checkpoint }
    );
    let rows = history(data)?;
    assert_eq!(rows.len(), 3);
    for original in originals {
        let after = details(data, original.task.id)?;
        assert_eq!(
            rows.iter().find(|row| row.id == original.task.id),
            Some(&after.task)
        );
        assert_eq!(after.task.status, original.task.status);
        assert_eq!(after.task.added, 0);
        assert_eq!(after.task.unresolved, u32::from(!succeeds));
        assert_eq!(after.task.resolved, succeeds);
        for (after, before) in after.attempts.iter().zip(original.attempts) {
            assert_eq!(after.result, before.result);
            assert_eq!(after.resolved, succeeds);
        }
    }
    if succeeds {
        assert!(run(data, Job::Retry(later_id), || {}).await.is_err());
        assert_eq!(history(data)?.len(), 3);
    }
    Ok(())
}

#[tokio::test]
async fn next_scheduled_slot_scans_only_the_normal_window_after_failed_retry() -> ImportResult<()> {
    let Some(root) = std::env::var_os("SOCIAL_YTD_FIXTURE_DIR").map(std::path::PathBuf::from)
    else {
        return isolated_ytd(
            concat!(
                module_path!(),
                "::next_scheduled_slot_scans_only_the_normal_window_after_failed_retry"
            ),
            "scan-normal-next-slot",
        );
    };
    let data = &root.join("data");
    let followed =
        account::follow_with_youtube(data, "https://youtube.com/@Demo", "", "", Some(true))?;
    let first_day = date::parse("2090-12-20")?;
    let next_day = date::parse("2090-12-21")?;
    let schedule = |day| async move {
        let started = date::local_boundary(day)? + 120_000;
        let prepared =
            prepare_scheduled(data, try_lease(data)?.unwrap(), started, started - 60_000)?.unwrap();
        let ManualResult::Youtube { task_id, .. } =
            run(data, Job::Scheduled(prepared), || {}).await?
        else {
            panic!("应返回 YouTube 定时任务");
        };
        details(data, task_id)
    };
    let checkpoint = || Youtube::open(data)?.anchor_channel(followed, next_day, 0);
    let first = schedule(first_day).await?;
    let window = first.attempts[0].target.window.unwrap();
    assert_eq!(first.task.status, StoredStatus::Partial);
    assert_eq!(first.task.added, 1);
    assert_eq!(first.task.unresolved, 1);
    let first_channel_attempts = first
        .attempts
        .iter()
        .filter(|attempt| attempt.target.stage == AttemptStage::Channel)
        .collect::<Vec<_>>();
    assert_eq!(first_channel_attempts.len(), 2);
    assert!(first_channel_attempts[1].target.automatic_retry);
    for attempt in first_channel_attempts {
        assert_eq!(attempt.target.window, Some(window));
        assert!(!attempt.result.complete_scan);
        assert_eq!(attempt.result.failures[0].video_id, VIDEO);
    }
    assert_eq!(checkpoint()?, window.from_date);
    let first_calls = calls(&root)?;
    assert_eq!(
        first_calls
            .iter()
            .filter(|call| call[0] == "info" && call[1] == VIDEO)
            .count(),
        2
    );

    let next = schedule(next_day).await?;
    let mut channel_attempts = next
        .attempts
        .iter()
        .filter(|attempt| attempt.target.stage == AttemptStage::Channel);
    let channel = channel_attempts.next().unwrap();
    assert!(channel_attempts.next().is_none());
    assert_eq!(channel.target.account_id, Some(followed));
    assert!(!channel.target.automatic_retry);
    let next_window = channel.target.window.unwrap();
    assert_eq!(next_window.from_date, window.from_date);
    assert_eq!(next_window.to_date, next_day);
    assert!(channel.result.complete_scan);
    assert_eq!(next.task.status, StoredStatus::Success);
    assert_eq!(next.task.added, 0);
    assert_eq!(checkpoint()?, next_day);
    let original = details(data, first.task.id)?.task;
    assert_eq!(original.unresolved, 0);
    assert!(original.resolved);
    assert_eq!(original.status, StoredStatus::Partial);
    assert!(!Youtube::open(data)?.contains(VIDEO)?);
    assert_eq!(
        &calls(&root)?[first_calls.len()..],
        &[
            serde_json::json!(["list", "Demo/videos"]),
            serde_json::json!(["info", "aBcDeFgHiJ2"]),
        ]
    );
    Ok(())
}

#[tokio::test]
async fn metric_failure_keeps_channel_progress_and_does_not_request_repair() -> ImportResult<()> {
    let Some(root) = std::env::var_os("SOCIAL_YTD_FIXTURE_DIR").map(std::path::PathBuf::from)
    else {
        return isolated_ytd(
            concat!(
                module_path!(),
                "::metric_failure_keeps_channel_progress_and_does_not_request_repair"
            ),
            "metrics-fail",
        );
    };
    let data = &root.join("data");
    let account =
        account::follow_with_youtube(data, "https://youtube.com/@Demo", "", "", Some(true))?;
    let day = date::parse("2090-12-21")?;
    for current in [date::before(day, 1)?, day] {
        let started = date::local_boundary(current)? + 120_000;
        let prepared =
            prepare_scheduled(data, try_lease(data)?.unwrap(), started, started - 60_000)?.unwrap();
        run(data, Job::Scheduled(prepared), || {}).await?;
    }
    let latest = details(data, history(data)?[0].id)?;
    assert_eq!(latest.task.status, StoredStatus::Partial);
    assert_eq!(latest.task.unresolved, 0);
    assert!(!latest.task.resolved);
    assert_eq!(latest.attempts.len(), 2);
    assert_eq!(latest.attempts[0].result.status, AttemptStatus::Success);
    assert_eq!(latest.attempts[1].target.stage, AttemptStage::Metrics);
    assert_eq!(latest.attempts[1].result.status, AttemptStatus::Failed);
    assert!(latest.attempts[1].result.reason.is_some());
    assert_eq!(Youtube::open(data)?.anchor_channel(account, day, 0)?, day);
    assert_eq!(metric_history(data, VIDEO)?.latest.views.unwrap().count, 12);
    Ok(())
}

#[tokio::test]
async fn manual_metric_sync_can_overlap_a_channel_run() -> ImportResult<()> {
    let Some(root) = std::env::var_os("SOCIAL_YTD_FIXTURE_DIR").map(std::path::PathBuf::from)
    else {
        return isolated_ytd(
            concat!(
                module_path!(),
                "::manual_metric_sync_can_overlap_a_channel_run"
            ),
            "sync",
        );
    };
    let data = &root.join("data");
    insert_video(data)?;
    account::follow_with_youtube(data, "https://youtube.com/@Demo", "", "", Some(true))?;
    let started = date::local_boundary(date::parse("2090-12-20")?)?;
    let prepared =
        prepare_scheduled(data, try_lease(data)?.unwrap(), started, started - 1)?.unwrap();
    let task = history(data)?[0].id;
    let updated = sync_metrics(data, VIDEO, || {}).await?;
    assert_eq!(updated.latest.likes.unwrap().count, 0);
    assert_eq!(details(data, task)?.task.status, StoredStatus::Running);
    let sync = history(data)?
        .into_iter()
        .find(|t| t.kind == crate::models::youtube::TaskKind::Metrics)
        .unwrap();
    assert_eq!(sync.status, StoredStatus::Success);
    assert_eq!(calls(&root)?, [serde_json::json!(["info", VIDEO])]);
    prepared.abandon(data)?;
    Ok(())
}

#[tokio::test]
async fn scheduled_scan_reuses_archived_dates_but_still_refreshes_recent_metrics(
) -> ImportResult<()> {
    use serde_json::json;

    let Some(root) = std::env::var_os("SOCIAL_YTD_FIXTURE_DIR").map(std::path::PathBuf::from)
    else {
        return isolated_ytd(
            concat!(
                module_path!(),
                "::scheduled_scan_reuses_archived_dates_but_still_refreshes_recent_metrics"
            ),
            "scan-archived-review",
        );
    };
    let data = &root.join("data");
    let account =
        account::follow_with_youtube(data, "https://youtube.com/@Demo", "", "", Some(true))?;
    let today = date::parse("2090-12-20")?;
    let from = date::before(today, 1)?;
    let old = date::before(today, 6)?;
    let started = date::local_boundary(today)? + 120_000;
    let slot = started - 60_000;
    let store = Youtube::open(data)?;
    store.anchor_channel(account, from, started)?;
    assert!(account::youtube_channel_id(data, account)?.is_none());
    for (id, day) in [(VIDEO, from), ("aBcDeFgHiJ3", old)] {
        assert!(store.archive(
            &Video {
                id: id.into(),
                channel_id: CHANNEL.into(),
                channel_handle_key: None,
                channel_name: "合成频道".into(),
                title: "原档".into(),
                url: format!("https://www.youtube.com/watch?v={id}"),
                published_date: day.to_string(),
                duration_ms: None,
            },
            &Transcript {
                text: "原逐字稿".into(),
                language: None,
                segments: vec![]
            },
            None,
            &[]
        )?);
    }
    let prepared = prepare_scheduled(data, try_lease(data)?.unwrap(), started, slot)?.unwrap();
    run(data, Job::Scheduled(prepared), || {}).await?;
    let task = details(data, history(data)?[0].id)?;
    let [scan, review] = task.attempts.as_slice() else {
        panic!("预期一条频道采集和一条互动更新");
    };
    assert!(scan.result.complete_scan);
    assert_eq!(scan.result.status, AttemptStatus::Success);
    assert_eq!(review.target.video_id.as_deref(), Some(VIDEO));
    assert_eq!(review.result.status, AttemptStatus::Success);
    assert_eq!(task.task.added, 1);
    assert_eq!(
        account::youtube_channel_id(data, account)?.as_deref(),
        Some(CHANNEL)
    );
    assert_eq!(store.anchor_channel(account, from, started + 1)?, today);
    assert_eq!(detail(data, VIDEO)?.transcript.text, "原逐字稿");
    let snapshots = metric_history(data, VIDEO)?.snapshots;
    assert_eq!(snapshots.len(), 1);
    assert_eq!(snapshots[0].planned_ms, Some(slot));
    assert_eq!(snapshots[0].values.likes, Some(0));
    assert_eq!(
        calls(&root)?,
        [
            json!(["list", "Demo/videos"]),
            json!(["info", "aBcDeFgHiJ2"]),
            json!(["download", "aBcDeFgHiJ2"]),
            json!(["info", VIDEO]), // Only the post-scan metric refresh looks up the archived video.
        ]
    );
    Ok(())
}

#[tokio::test]
async fn restricted_requests_pause_in_place_and_private_videos_are_skipped() -> ImportResult<()> {
    use crate::models::{batch::Control, youtube::RunPhase};
    use serde_json::json;

    let Some(root) = std::env::var_os("SOCIAL_YTD_FIXTURE_DIR").map(std::path::PathBuf::from)
    else {
        let name = concat!(
            module_path!(),
            "::restricted_requests_pause_in_place_and_private_videos_are_skipped"
        );
        for mode in ["restricted", "stop-restricted", "private"] {
            isolated_ytd(name, mode)?;
        }
        return Ok(());
    };
    let mode = std::env::var("SOCIAL_YTD_FIXTURE")?;
    let data = &root.join("data");
    let account =
        account::follow_with_youtube(data, "https://youtube.com/@Demo", "", "", Some(true))?;
    let day = date::parse("2090-12-20")?;
    let started = date::local_boundary(day)? + 120_000;
    let prepared =
        prepare_scheduled(data, try_lease(data)?.unwrap(), started, started - 60_000)?.unwrap();
    let id = history(data)?[0].id;
    let pauses = Cell::new(0);
    let stop = mode == "stop-restricted";
    let changed = || {
        let Some(state) = run_state(data, id) else {
            return;
        };
        if state.phase != RunPhase::Paused {
            assert!(!state.restricted);
            return;
        }
        assert!(state.restricted);
        pauses.set(pauses.get() + 1);
        let downloaded = calls(&root).unwrap().last().unwrap()[0] == "download";
        assert_eq!(
            Youtube::open(data).unwrap().contains(VIDEO).unwrap(),
            downloaded
        );
        control(
            data,
            id,
            if stop {
                Control::Stop
            } else {
                Control::Continue
            },
        )
        .unwrap();
    };
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        run(data, Job::Scheduled(prepared), changed),
    )
    .await??;
    let finished = details(data, id)?;
    assert_eq!(finished.attempts.len(), 1);
    assert!(finished.attempts[0].result.failures.is_empty());
    let events = &finished.attempts[0].restrictions;
    if mode == "private" {
        assert!(events.is_empty());
    } else {
        assert_eq!(events.len(), if stop { 4 } else { 5 });
        assert!(events.last().unwrap().paused);
        assert!(events[..events.len() - 1].iter().all(|e| !e.paused));
        if !stop {
            assert_eq!(
                events[0].reason,
                crate::models::youtube::Restriction::Http429
            );
        }
    }
    let second = "aBcDeFgHiJ2";
    let mut expected = vec![
        json!(["list", "Demo/videos"]),
        json!(["info", VIDEO]),
        json!(["info", second]),
    ];
    let (count, added) = match mode.as_str() {
        "private" => (0, 0),
        "stop-restricted" => {
            expected.push(json!(["download", VIDEO]));
            expected.extend([(); 4].map(|_| json!(["download", second])));
            (1, 1)
        }
        _ => {
            expected.extend([json!(["info", second]), json!(["download", VIDEO])]);
            expected.extend([(); 5].map(|_| json!(["download", second])));
            (1, 2)
        }
    };
    assert_eq!(pauses.get(), count);
    assert_eq!(calls(&root)?, expected);
    assert_eq!(finished.task.added, added);
    assert_eq!(
        finished.task.status,
        if stop {
            StoredStatus::Interrupted
        } else {
            StoredStatus::Success
        }
    );
    assert_eq!(
        Youtube::open(data)?.anchor_channel(account, day, started + 1)?,
        if stop {
            finished.attempts[0].target.window.unwrap().from_date
        } else {
            day
        }
    );
    Ok(())
}

#[tokio::test]
async fn channel_controls_wait_at_safe_boundaries_and_keep_partial_archive_without_advancing(
) -> ImportResult<()> {
    use crate::models::{
        batch::Control,
        youtube::{RunPhase, VideoProgress, USER_STOP_REASON},
    };
    use serde_json::json;

    let Some(root) = std::env::var_os("SOCIAL_YTD_FIXTURE_DIR").map(std::path::PathBuf::from)
    else {
        return isolated_ytd(concat!(module_path!(), "::channel_controls_wait_at_safe_boundaries_and_keep_partial_archive_without_advancing"), "control");
    };
    let data = &root.join("data");
    let account =
        account::follow_with_youtube(data, "https://youtube.com/@Demo", "", "", Some(true))?;
    let day = date::parse("2090-12-20")?;
    let started = date::local_boundary(day)? + 120_000;
    let prepared =
        prepare_scheduled(data, try_lease(data)?.unwrap(), started, started - 60_000)?.unwrap();
    let task_id = history(data)?[0].id;
    let stage = Cell::new(0);
    let discovered = Cell::new(0);
    let changed = || {
        let Some(state) = run_state(data, task_id) else {
            return;
        };
        match (stage.get(), state.phase, state.videos) {
            (0, RunPhase::Running, None) => {
                assert!(control(data, task_id + 1, Control::Stop).is_err());
                control(data, task_id, Control::Pause).unwrap();
                assert_eq!(run_state(data, task_id).unwrap().phase, RunPhase::Pausing);
                stage.set(1);
            }
            (1, RunPhase::Paused, None) => {
                assert!(!root.join("calls.jsonl").exists());
                stage.set(2);
                control(data, task_id, Control::Continue).unwrap();
            }
            (2, RunPhase::Running, Some(VideoProgress::Scan { found })) => {
                assert_eq!(found, discovered.get());
                discovered.set(found + 1);
            }
            (2, RunPhase::Running, Some(VideoProgress::Process { done: 1, total: 2 })) => {
                assert_eq!(discovered.get(), 3);
                control(data, task_id, Control::Pause).unwrap();
                stage.set(3);
            }
            (3, RunPhase::Paused, Some(VideoProgress::Process { done: 1, total: 2 })) => {
                assert!(Youtube::open(data).unwrap().contains(VIDEO).unwrap());
                assert_eq!(
                    calls(&root).unwrap().last(),
                    Some(&json!(["download", VIDEO]))
                );
                control(data, task_id, Control::Stop).unwrap();
                assert!(control(data, task_id, Control::Continue).is_err());
                stage.set(4);
            }
            _ => {}
        }
    };
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        run(data, Job::Scheduled(prepared), changed),
    )
    .await??;
    assert!(matches!(
        result,
        ManualResult::Youtube {
            status: TaskStatus::Interrupted,
            ..
        }
    ));
    assert_eq!(stage.get(), 4);
    assert!(run_state(data, task_id).is_none());
    assert!(control(data, task_id, Control::Pause).is_err());
    assert_eq!(
        calls(&root)?,
        [
            json!(["list", "Demo/videos"]),
            json!(["info", VIDEO]),
            json!(["info", "aBcDeFgHiJ2"]),
            json!(["download", VIDEO])
        ]
    );
    let finished = details(data, task_id)?;
    assert_eq!(finished.task.status, StoredStatus::Interrupted);
    assert!(finished.task.ended_ms.is_some());
    assert_eq!(finished.task.error.as_deref(), Some(USER_STOP_REASON));
    assert_eq!(finished.task.added, 1);
    assert_eq!(finished.task.unresolved, 1);
    let [attempt] = finished.attempts.as_slice() else {
        panic!("控制不应发起重试或互动更新")
    };
    assert_eq!(attempt.result.status, AttemptStatus::Interrupted);
    assert!(!attempt.result.complete_scan);
    assert_eq!(
        Youtube::open(data)?.anchor_channel(account, day, started + 1)?,
        attempt.target.window.unwrap().from_date
    );
    Ok(())
}

#[tokio::test]
async fn po_token_setting_starts_service_for_collection_and_stops_when_finished() -> ImportResult<()>
{
    let Some(root) = std::env::var_os("SOCIAL_YTD_FIXTURE_DIR").map(std::path::PathBuf::from)
    else {
        return isolated_ytd(
            concat!(
                module_path!(),
                "::po_token_setting_starts_service_for_collection_and_stops_when_finished"
            ),
            "po-token",
        );
    };
    let data = &root.join("data");
    let cookies = root.join("登录 cookies.txt");
    fs::write(&cookies, "initial")?;
    let cfg = crate::services::schedule::configuration(data)?;
    crate::services::schedule::save_with_cookies(
        data,
        cfg.settings,
        cfg.plan,
        crate::services::schedule::CookieChange::Replace(cookies.clone()),
    )?;
    // Collect a different video so the scheduled task also needs a transcript.
    assert!(matches!(
        run(
            data,
            Job::Link("https://youtu.be/aBcDeFgHiJ2".into()),
            || {}
        )
        .await?,
        ManualResult::Youtube {
            status: TaskStatus::Success,
            ..
        }
    ));
    assert!(!root.join("po-token.log").exists());
    let first_envs: Vec<Value> = fs::read_to_string(root.join("po-token-env.jsonl"))?
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    assert!(!first_envs.is_empty());
    assert!(first_envs
        .iter()
        .all(|entry| entry[1] == "false" && entry[2].is_null()));

    let account =
        account::follow_with_youtube(data, "https://youtube.com/@Demo", "", "", Some(true))?;
    account::refresh_youtube_profile(data, account).await?;
    fs::write(&cookies, "updated")?;
    // Scheduled collection must use the saved GPU switch without a device number.
    let mut cfg = crate::services::schedule::configuration(data)?;
    cfg.plan.youtube.po_token = true;
    cfg.plan.youtube.use_gpu = true;
    crate::services::schedule::save(data, cfg.settings, cfg.plan)?;
    enable_before_fixture_slots(data, account)?;
    let started = chrono::NaiveDate::from_ymd_opt(2026, 1, 6)
        .unwrap()
        .and_hms_opt(8, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp_millis();
    let prepared = prepare_scheduled(data, try_lease(data)?.unwrap(), started, started)?.unwrap();
    fs::remove_file(root.join("po-token-env.jsonl"))?;

    assert!(matches!(
        run(data, Job::Scheduled(prepared), || {}).await?,
        ManualResult::Youtube {
            status: TaskStatus::Success,
            ..
        }
    ));
    assert_eq!(
        fs::read_to_string(root.join("po-token.log"))?,
        "start\nstop\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("devices.log"))?,
        "--cpu\n--gpu\n"
    );
    let second_envs: Vec<Value> = fs::read_to_string(root.join("po-token-env.jsonl"))?
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    assert!(!second_envs.is_empty());
    assert!(second_envs
        .iter()
        .all(|entry| entry[1] == "true" && entry[2] == "http://127.0.0.1:45888"));
    Ok(())
}

#[tokio::test]
async fn po_token_startup_failure_aborts_manual_and_scheduled_tasks() -> ImportResult<()> {
    let Some(root) = std::env::var_os("SOCIAL_YTD_FIXTURE_DIR").map(std::path::PathBuf::from)
    else {
        return isolated_ytd(
            concat!(
                module_path!(),
                "::po_token_startup_failure_aborts_manual_and_scheduled_tasks"
            ),
            "po-token-fail",
        );
    };
    let data = &root.join("data");
    let mut cfg = crate::services::schedule::configuration(data)?;
    cfg.plan.youtube.po_token = true;
    crate::services::schedule::save(data, cfg.settings, cfg.plan)?;

    let err = run(data, Job::Link(format!("https://youtu.be/{VIDEO}")), || {})
        .await
        .err()
        .expect("PO Token 启动失败时手动采集应报错")
        .to_string();
    assert!(err.contains("PO Token 验证服务启动失败"), "{err}");
    assert!(err.contains("缺少 Node.js 22+"), "{err}");
    assert!(history(data)?.is_empty());

    let account =
        account::follow_with_youtube(data, "https://youtube.com/@Demo", "", "", Some(true))?;
    enable_before_fixture_slots(data, account)?;
    let started = chrono::NaiveDate::from_ymd_opt(2026, 1, 6)
        .unwrap()
        .and_hms_opt(8, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp_millis();
    let prepared = prepare_scheduled(data, try_lease(data)?.unwrap(), started, started)?.unwrap();
    let err = run(data, Job::Scheduled(prepared), || {})
        .await
        .err()
        .expect("PO Token 启动失败时定时采集应报错")
        .to_string();
    assert!(err.contains("PO Token 验证服务启动失败"), "{err}");
    let tasks = history(data)?;
    let [task] = tasks.as_slice() else {
        panic!("定时任务应保留失败记录")
    };
    assert_eq!(task.status, StoredStatus::Failed);
    assert!(task
        .error
        .as_deref()
        .is_some_and(|m| m.contains("缺少 Node.js 22+")));
    let detail = details(data, task.id)?;
    assert_eq!(detail.attempts[0].result.status, AttemptStatus::Failed);
    Ok(())
}
