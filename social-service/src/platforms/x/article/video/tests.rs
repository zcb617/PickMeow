#![cfg(unix)]

use super::super::repair::REPAIR_TIME;
use super::{check_file, download_from, download_with, run, valid_url, Failure};
use crate::models::{sync_settings::SyncSettings, ImportResult};
use std::{
    fs,
    future::{poll_fn, Future},
    io::ErrorKind,
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
    task::Poll,
    time::Duration,
};
use tauri::async_runtime::block_on;
use tokio::time::{sleep, timeout_at, Instant};

#[test]
fn reported_path_must_be_an_in_bounds_nonempty_regular_video() -> ImportResult<()> {
    let root = tempfile::tempdir()?;
    let directory = root.path().join("request");
    fs::create_dir(&directory)?;
    let content = b"\0\0\0\x18ftypisom";
    let good = directory.join("arbitrary-name-from-after-move");
    fs::write(&good, content)?;
    assert_eq!(
        check_file(&good, &directory, content.len() as u64).unwrap(),
        "mp4"
    );
    assert!(matches!(
        check_file(&good, &directory, content.len() as u64 - 1),
        Err(Failure::Size { bytes: Some(bytes), limit })
            if bytes == content.len() as u64 && limit == bytes - 1
    ));
    let outside = root.path().join("not-the-request.mp4");
    fs::write(&outside, content)?;
    let link = directory.join("unexpected-link.mp4");
    symlink(&good, &link)?;
    let empty = directory.join("empty.mp4");
    fs::write(&empty, b"")?;
    for path in [&outside, &link, &empty, &directory] {
        assert!(matches!(
            check_file(path, &directory, 32),
            Err(Failure::Incomplete)
        ));
    }
    let wrong = directory.join("wrong.mp4");
    fs::write(&wrong, b"not video")?;
    assert!(matches!(
        check_file(&wrong, &directory, 32),
        Err(Failure::Type)
    ));
    Ok(())
}

#[test]
fn size_failure_distinguishes_one_byte_over_the_limit() {
    let limit = 32 * 1024 * 1024;
    assert_eq!(
        Failure::Size {
            bytes: Some(limit + 1),
            limit
        }
        .message(),
        "视频大小 32.000001 MiB，超过同步上限 32 MiB"
    );
}

#[test]
fn download_x_cli_maps_missing_binary_and_remote_errors() -> ImportResult<()> {
    let root = tempfile::tempdir()?;
    let missing = root.path().join("missing-ytd");
    let end = Instant::now() + Duration::from_secs(5);
    assert!(matches!(
        block_on(download_from(
            &missing,
            "https://video.twimg.com/sample.mp4",
            root.path(),
            root.path(),
            "test",
            1024,
            end,
        )),
        Err(Failure::Unavailable)
    ));

    let mock = root.path().join("ytd");
    fs::write(
        &mock,
        r#"#!/usr/bin/env python3
import json, pathlib, sys
assert sys.argv[1] == 'download-x'
assert '-o' in sys.argv and '--max-bytes' in sys.argv and '--json' in sys.argv
msg = pathlib.Path(sys.argv[sys.argv.index('-o') + 1]).parent.joinpath('err.txt').read_text()
print(json.dumps({'ok': False, 'error': {'code': 'EXECUTION_FAILED', 'message': msg}}))
sys.exit(1)
"#,
    )?;
    fs::set_permissions(&mock, fs::Permissions::from_mode(0o700))?;
    for (msg, expected) in [
        ("X 视频超过本次下载的大小上限", "视频超过同步上限"),
        ("X 视频服务器拒绝或限制下载", "访问受限"),
        ("连接或读取 X 视频时超时", "下载超时"),
        (
            "X 视频文件类型与网址或媒体响应不符",
            "媒体地址或文件类型不支持",
        ),
        ("X 视频响应为空或不完整", "媒体内容不完整"),
        ("无法下载 X 视频，请检查直链是否有效", "视频下载失败"),
    ] {
        fs::write(root.path().join("err.txt"), msg)?;
        let err = block_on(download_from(
            &mock,
            "https://video.twimg.com/sample.mp4",
            root.path(),
            root.path(),
            "test",
            1024,
            Instant::now() + Duration::from_secs(5),
        ))
        .unwrap_err();
        assert!(
            err.message().contains(expected),
            "{msg} -> {}",
            err.message()
        );
    }
    Ok(())
}

#[test]
fn request_timeout_and_outer_cancellation_kill_the_entire_process_group() -> ImportResult<()> {
    block_on(async {
        for outer_cancels in [false, true] {
            let root = tempfile::tempdir()?;
            let mut command = Command::new("sh");
            command
                .args(["-c", "(touch started; sleep 1; touch leaked) & wait"])
                .current_dir(root.path());
            let soon = Instant::now() + Duration::from_millis(300);
            if outer_cancels {
                assert!(
                    timeout_at(soon, run(&mut command, soon + Duration::from_secs(2)))
                        .await
                        .is_err()
                );
            } else {
                assert_eq!(
                    run(&mut command, soon).await.unwrap_err().kind(),
                    ErrorKind::TimedOut
                );
            }
            assert!(root.path().join("started").is_file());
            sleep(Duration::from_millis(800)).await;
            assert!(
                !root.path().join("leaked").exists(),
                "a downloader descendant survived"
            );
        }
        Ok(())
    })
}

fn deadline_ytd(root: &Path) -> ImportResult<PathBuf> {
    let exe = root.join("mock-ytd");
    fs::write(
        &exe,
        r#"#!/bin/sh
set -e
[ "$1" = download-x ]
dir="$4"
marker="$(dirname "$dir")"
touch "$marker/ytd.started"
if [ -f "$marker/ytd.slow" ]; then sleep 4; fi
if [ -f "$marker/ytd.late" ]; then sleep 0.4; fi
printf '\000\000\000\030ftypisom' > "$dir/media.mp4"
printf '{"ok":true,"data":{"video_path":"%s/media.mp4","file_size":8}}\n' "$dir"
touch "$marker/ytd.completed"
"#,
    )?;
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o700))?;
    Ok(exe)
}

#[test]
fn successful_process_observed_after_request_deadline_does_not_archive() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let folder = tmp.path().join("$USER/%(id)s");
    fs::create_dir_all(&folder)?;
    let exe = deadline_ytd(&folder)?;
    fs::write(folder.join("ytd.late"), "")?;
    let src = valid_url("https://video.twimg.com/test.mp4").unwrap();
    block_on(async {
        let end = Instant::now() + Duration::from_millis(200);
        let work = download_with(&exe, &src, &folder, &folder, "test", 32, end);
        tokio::pin!(work);
        poll_fn(|cx| {
            assert!(work.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        // Deliberately do not repoll the task until the child's success and the timer are both ready.
        std::thread::sleep(Duration::from_millis(600));
        assert!(folder.join("ytd.completed").is_file());
        assert!(matches!(work.await, Err(Failure::Timeout)));
    });
    assert!(!folder.join("test.mp4").exists());
    assert!(!folder.join(".x-video-download").exists());
    assert_eq!(fs::read_dir(tmp.path())?.count(), 1);
    assert_eq!(fs::read_dir(tmp.path().join("$USER"))?.count(), 1);
    Ok(())
}

async fn video_at(
    exe: &Path,
    root: &Path,
    budget: Duration,
    elapsed_seconds: u64,
) -> Result<String, Failure> {
    let started = Instant::now() - Duration::from_secs(elapsed_seconds);
    download_from(
        exe,
        "https://video.twimg.com/file.mp4",
        root,
        root,
        "test",
        32,
        started + budget,
    )
    .await
}

#[test]
fn repair_video_can_start_after_241_seconds() -> ImportResult<()> {
    let root = tempfile::tempdir()?;
    let exe = deadline_ytd(root.path())?;
    let file = block_on(video_at(&exe, root.path(), REPAIR_TIME, 241)).map_err(|e| e.message())?;
    assert!(root.path().join("ytd.started").is_file());
    assert!(root.path().join(file).is_file());
    Ok(())
}

#[test]
fn repair_video_cannot_outlive_the_remaining_600_second_budget() -> ImportResult<()> {
    let root = tempfile::tempdir()?;
    let exe = deadline_ytd(root.path())?;
    fs::write(root.path().join("ytd.slow"), "")?;
    assert!(matches!(
        block_on(video_at(&exe, root.path(), REPAIR_TIME, 598)),
        Err(Failure::ArticleTimeout)
    ));
    assert!(root.path().join("ytd.started").is_file());
    assert!(!root.path().join("test.mp4").exists());
    assert!(!root.path().join(".x-video-download").exists());
    Ok(())
}

#[test]
fn exhausted_repair_and_capture_budgets_never_start_video() -> ImportResult<()> {
    let capture = Duration::from_secs(u64::from(SyncSettings::default().article_timeout_seconds));
    for budget in [REPAIR_TIME, capture] {
        let elapsed = budget.as_secs();
        let root = tempfile::tempdir()?;
        let exe = deadline_ytd(root.path())?;
        assert!(matches!(
            block_on(video_at(&exe, root.path(), budget, elapsed)),
            Err(Failure::ArticleTimeout)
        ));
        assert!(!root.path().join("ytd.started").exists());
        assert!(!root.path().join(".x-video-download").exists());
    }
    Ok(())
}
