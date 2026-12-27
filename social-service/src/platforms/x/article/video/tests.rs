#![cfg(unix)]

use super::super::repair::REPAIR_TIME;
use super::{
    check_file, download_from, download_with, run, valid_url, Failure, Venv, INSTALL_TIME,
};
use crate::models::{sync_settings::SyncSettings, ImportResult};
use std::{
    fs,
    future::{poll_fn, Future},
    io::ErrorKind,
    os::unix::fs::{symlink, PermissionsExt},
    path::Path,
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
fn bridge_reports_only_a_valid_content_length_from_the_vendor_header_check() -> ImportResult<()> {
    // The staged app/ check does not contain the video project's Git submodule.
    let fixture = r#"
class MediaError(Exception):
    pass


def check_headers(response, limit):
    if 'Retry-After' in response.headers:
        raise MediaError('blocked')
    if response.headers['Content-Type'] != 'video/mp4':
        raise MediaError('type')
    length = response.headers.get('Content-Length')
    if length == 'bad':
        raise MediaError('incomplete')
    if length is not None and int(length) > limit:
        raise MediaError('size')

def download(url, limit):
    from __main__ import Reply
    check_headers(Reply(), limit)
    raise MediaError('size')  # Simulate a bounded body exceeding the limit.
"#;
    let root = tempfile::tempdir()?;
    let module = root.path().join("vendor_fixture.py");
    fs::write(&module, fixture)?;
    assert_bridge_reports(&module)
}

#[test]
#[ignore = "requires the checked-out vendor project and yt-dlp in isolated Python"]
fn bridge_supports_the_bundled_vendor_downloader() -> ImportResult<()> {
    let module = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../vendor/youtube-video-download-help-skill/scripts/x_workspace_download.py");
    assert_bridge_reports(&module)
}

fn assert_bridge_reports(module: &Path) -> ImportResult<()> {
    use std::{io::Write, process::Stdio};
    let root = tempfile::tempdir()?;
    // Only replace the network transport; exercise the real download and body limits.
    let network = r#"
import http.client, io, sys
scenario = sys.argv[2]

class Reply(io.BytesIO):
    status = 200
    headers = http.client.HTTPMessage()
    headers['Content-Type'] = 'text/html' if scenario == 'type' else 'video/mp4'
    if scenario != 'body':
        headers['Content-Length'] = {'invalid': 'bad', 'overflow': str(1 << 64)}.get(scenario, '100')
    if scenario == 'duplicate':
        headers['Content-Length'] = '101'
    if scenario == 'chunked':
        headers['Transfer-Encoding'] = 'chunked'
    if scenario == 'blocked':
        headers['Retry-After'] = '5'
    def __init__(self):
        super().__init__(b'x' * (100 if scenario == 'body' else 10))

class Connection:
    def __init__(self, host, timeout):
        assert host == 'video.twimg.com' and timeout == 20
    def request(self, method, target, headers):
        assert method == 'GET'
    def getresponse(self):
        return Reply()
    def close(self):
        pass

http.client.HTTPSConnection = Connection
"#;
    let script = format!("{network}\n{}", include_str!("../video_bridge.py"));
    for (scenario, code, length) in [
        ("known", "size", Some(100)),
        ("body", "size", None),
        ("duplicate", "incomplete", None),
        ("chunked", "incomplete", None),
        ("invalid", "incomplete", None),
        ("overflow", "size", None),
        ("type", "type", None),
        ("blocked", "blocked", None),
    ] {
        let mut child = Command::new("python3")
            .args(["-I", "-c", &script])
            .arg(module)
            .arg(scenario)
            .current_dir(root.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        child.stdin.take().unwrap().write_all(
            serde_json::json!({
                "url": "https://video.twimg.com/sample.mp4", "directory": root.path(), "max_bytes": 32,
            })
            .to_string()
            .as_bytes(),
        )?;
        let output = child.wait_with_output()?;
        assert_eq!(output.status.code(), Some(1), "{scenario}");
        let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(report["error"], code, "{scenario}");
        assert_eq!(report["content_length"].as_u64(), length, "{scenario}");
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

fn deadline_project(root: &Path) -> ImportResult<()> {
    let bin = root.join("x-article-video/venv/bin");
    fs::create_dir_all(&bin)?;
    fs::write(bin.join("yt-dlp"), "stub")?;
    let python = bin.join("python");
    fs::write(
        &python,
        r#"#!/bin/sh
set -e
[ "$4" = -c ] && exit 0
[ "$4" = -I ] && [ "$5" = -c ]
module="$7"
touch "$module.started"
if [ -f "$module.slow" ]; then sleep 4; fi
if [ -f "$module.late" ]; then sleep 0.4; fi
printf '\000\000\000\030ftypisom' > media.mp4
printf '{"video_path":"%s/media.mp4"}\n' "$PWD"
touch "$module.completed"
"#,
    )?;
    fs::set_permissions(python, fs::Permissions::from_mode(0o700))?;
    fs::create_dir(root.join("scripts"))?;
    fs::write(root.join("scripts/download_video.py"), "stub")?;
    fs::write(root.join("scripts/x_workspace_download.py"), "stub")?;
    Ok(())
}

#[test]
fn successful_process_observed_after_request_deadline_does_not_archive() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let folder = tmp.path().join("$USER/%(id)s");
    fs::create_dir_all(&folder)?;
    deadline_project(&folder)?;
    let module = folder.join("scripts/x_workspace_download.py");
    fs::write(module.with_extension("py.late"), "")?;
    let venv = Venv::new(&folder.join("x-article-video/venv")).map_err(|e| e.message())?;
    let src = valid_url("https://video.twimg.com/test.mp4").unwrap();
    block_on(async {
        let end = Instant::now() + Duration::from_millis(200);
        let work = download_with(&venv, &module, &src, &folder, "test", 32, end);
        tokio::pin!(work);
        poll_fn(|cx| {
            assert!(work.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        // Deliberately do not repoll the task until the child's success and the timer are both ready.
        std::thread::sleep(Duration::from_millis(600));
        assert!(module.with_extension("py.completed").is_file());
        assert!(matches!(work.await, Err(Failure::Timeout)));
    });
    assert!(!folder.join("test.mp4").exists());
    assert!(!folder.join(".x-video-download").exists());
    assert_eq!(fs::read_dir(tmp.path())?.count(), 1);
    assert_eq!(fs::read_dir(tmp.path().join("$USER"))?.count(), 1);
    Ok(())
}

async fn video_at(root: &Path, budget: Duration, elapsed_seconds: u64) -> Result<String, Failure> {
    let started = Instant::now() - Duration::from_secs(elapsed_seconds);
    download_from(
        Some(root),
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
    deadline_project(root.path())?;
    let file = block_on(video_at(root.path(), REPAIR_TIME, 241)).map_err(|e| e.message())?;
    assert!(root
        .path()
        .join("scripts/x_workspace_download.py.started")
        .is_file());
    assert!(root.path().join(file).is_file());
    Ok(())
}

#[test]
fn repair_video_cannot_outlive_the_remaining_600_second_budget() -> ImportResult<()> {
    let root = tempfile::tempdir()?;
    deadline_project(root.path())?;
    fs::write(root.path().join("scripts/x_workspace_download.py.slow"), "")?;
    assert!(matches!(
        block_on(video_at(root.path(), REPAIR_TIME, 598)),
        Err(Failure::ArticleTimeout)
    ));
    assert!(root
        .path()
        .join("scripts/x_workspace_download.py.started")
        .is_file());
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
        deadline_project(root.path())?;
        assert!(matches!(
            block_on(video_at(root.path(), budget, elapsed)),
            Err(Failure::ArticleTimeout)
        ));
        assert!(!root
            .path()
            .join("scripts/x_workspace_download.py.started")
            .exists());
        assert!(!root.path().join(".x-video-download").exists());
    }
    Ok(())
}

#[test]
#[ignore = "requires Python 3/venv and yt-dlp/python-dotenv wheels from PyPI or PIP_FIND_LINKS"]
fn video_project_bootstraps_a_clean_venv_with_real_dependencies() -> ImportResult<()> {
    block_on(async {
        let root = tempfile::tempdir()?;
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../vendor/youtube-video-download-help-skill/scripts/download_video.py");
        let end = Instant::now() + INSTALL_TIME;
        let venv = Venv::prepare(root.path(), &script, end)
            .await
            .map_err(|e| e.message())?;
        assert!(venv.ready(end).await);
        let config = root.path().join("x-article-video/venv/pyvenv.cfg");
        assert!(fs::read_to_string(config)?.contains("include-system-site-packages = false"));
        let installed = fs::metadata(venv.python.with_file_name("yt-dlp"))?.modified()?;
        Venv::prepare(root.path(), &script, end)
            .await
            .map_err(|e| e.message())?;
        assert_eq!(
            fs::metadata(venv.python.with_file_name("yt-dlp"))?.modified()?,
            installed
        );
        Ok(())
    })
}
