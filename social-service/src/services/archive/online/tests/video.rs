use super::{article_service, ArticleService};
use super::{column_page, follow_author, mock_browser, serve_tab, Batch, ImportResult, ID, URL};
use crate::{
    models::sync_settings::SyncSettings,
    platforms::x::article::TEST_MEDIA_ELAPSED,
    services::{archive, sync_settings},
};
use serde_json::{json, Value};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::Command,
    sync::OnceLock,
    time::{Duration, Instant},
};
use tauri::async_runtime::block_on;

const FIXTURE: &str = include_str!("../../../../platforms/x/article/fixtures/video-slots.json");

fn page(published: &str) -> Value {
    let mut response: Value = serde_json::from_str(FIXTURE).unwrap();
    let entries = response["data"]["threaded_conversation_with_injections_v2"]
        .as_array_mut()
        .unwrap();
    // The same response contains another article using identical Draft.js keys.
    let mut other = entries[0].clone();
    other["tweet_results"]["result"]["rest_id"] = json!("888");
    other["tweet_results"]["result"]["article"]["article_results"]["result"]["media_entities"][2]
        ["media_info"]["variants"][1]["url"] = json!("https://video.twimg.com/fixture/wrong.mp4");
    entries.insert(0, other);
    json!({
        "url":URL, "published":published, "title":"视频示例", "complete":true, "body":"开头\n结尾", "metrics":{}, "links":[],
        "blocks":[{"type":"text","text":"开头"},
            {"type":"image","url":"https://pbs.twimg.com/media/NEW?format=jpg&name=small"},
            {"type":"video","url":"blob:https://x.com/no-player-url","videoSlot":["eakos",0]},
            {"type":"text","text":"结尾"},
            {"type":"video","url":"https://video.twimg.com/fixture/wrong-player.mp4","videoSlot":["1mjpg",0]}],
        "article_response":response, "download":{"data":"/9j/2Q=="},
    })
}

fn configure_project(directory: &Path) -> ImportResult<()> {
    fs::create_dir_all(directory.join("scripts"))?;
    fs::write(
        directory.join("scripts/download_video.py"),
        "raise AssertionError('not the X entry point')",
    )?;
    fs::write(
        directory.join("scripts/x_workspace_download.py"),
        r#"
import os
from http.client import HTTPMessage
from pathlib import Path
import time
from types import SimpleNamespace
from urllib.parse import urlsplit

class MediaError(Exception):
    pass


def main():
    raise AssertionError('the desktop must not call the legacy size-capped entry point')


def check_headers(response, limit):
    if int(response.headers['Content-Length']) > limit:
        raise MediaError('size')


def download(url, limit):
    url = urlsplit(url)
    assert url.hostname == 'video.twimg.com'
    name = Path(url.path).name
    assert name in ('first.mp4', 'second.webm', 'third.mp4')
    log = Path(os.environ['TEST_VIDEO_DATA']) / 'project' / 'calls'
    configured = log.with_name('video-max-mib')
    expected = int(configured.read_text()) if configured.exists() else 32
    assert limit == expected * 1024 * 1024
    assert Path.cwd().name == '.x-video-download'
    previous = log.read_text().splitlines() if log.exists() else []
    with log.open('a') as stream:
        stream.write(name + '\n')
    if log.with_name('limit').exists():
        raise MediaError('blocked')
    if name == 'second.webm' and log.with_name('slow').exists():
        assert (Path.cwd().parent / '视频/001.mp4').is_file()
        time.sleep(10)
    if name == 'first.mp4' and log.with_name('known-size').exists():
        headers = HTTPMessage()
        headers['Content-Length'] = '122263962'
        check_headers(SimpleNamespace(headers=headers), limit)
    if name == 'second.webm' and log.with_name('unknown-size').exists():
        raise MediaError('size')
    if name == 'second.webm' and name not in previous:
        raise MediaError('http')
    if name == 'first.mp4' and log.with_name('request-timeout').exists():
        Path('media.mp4.part').write_bytes(b'incomplete')
        raise MediaError('timeout')
    if name == 'first.mp4':
        assert url.query == 'token=synthetic-private'
        content = b'\0\0\0\x18ftypisom' + b'first'
    elif name == 'third.mp4':
        assert url.query == 'tag=3'
        content = b'\0\0\0\x18ftypisom' + b'third'
    else:
        content = b'\x1a\x45\xdf\xa3\x42\x82\x84webm' + b'0' * 256
    path = Path.cwd() / 'name-from-after-move'
    path.write_bytes(content)
    if log.with_name('bulk').exists():
        with path.open('r+b') as stream:
            stream.truncate(limit)
    return {'video_path': str(path)}
"#,
    )?;
    archive::set_article_video_project(directory.to_path_buf())?;
    Ok(())
}

fn project(data: &Path) -> ImportResult<()> {
    static PROJECT: OnceLock<tempfile::TempDir> = OnceLock::new();
    PROJECT.get_or_init(|| {
        let project = tempfile::tempdir().unwrap();
        configure_project(project.path()).unwrap();
        project
    });
    fs::create_dir(data.join("project"))?;
    let bin = data.join("x-article-video/venv/bin");
    fs::create_dir_all(&bin)?;
    let python = bin.join("python");
    fs::write(
        &python,
        r#"#!/bin/sh
export TEST_VIDEO_DATA="$(dirname "$0")/../../.."
if [ "$4" = -c ]; then
    if [ -f "$TEST_VIDEO_DATA/project/setup-fails" ]; then
        echo attempt >> "$TEST_VIDEO_DATA/project/checks"
        exit 1
    fi
    exit 0
fi
if [ "$4" = -m ] && [ "$5" = pip ] && [ -f "$TEST_VIDEO_DATA/project/exit-install" ]; then
    exec "$TEST_VIDEO_DATA/project/stall"
fi
if [ -f "$TEST_VIDEO_DATA/project/exit-download" ]; then
    printf 'incomplete' > media.mp4.part
    exec "$TEST_VIDEO_DATA/project/stall"
fi
exec python3 "$@"
"#,
    )?;
    fs::set_permissions(python, fs::Permissions::from_mode(0o700))?;
    fs::write(bin.join("yt-dlp"), "not used by the stub")?;
    Ok(())
}

#[test]
fn scheduled_video_collection_repair_and_manual_resync_share_only_the_project_downloader(
) -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    project(data)?;
    follow_author(data)?;
    let listener = mock_browser(data)?;
    let now = chrono::Utc::now();
    let published =
        (now - chrono::Duration::days(10)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let server = std::thread::spawn(move || {
        serve_tab(
            &listener,
            "https://x.com/example_user/articles",
            column_page(&[(ID, &published)]),
        );
        for _ in 0..4 {
            serve_tab(&listener, URL, page(&published));
        }
        let mut bulk = page(&published);
        bulk["blocks"] = json!([{"type":"text","text":"开头\n结尾"}]);
        for _ in 0..6 {
            bulk["blocks"]
                .as_array_mut()
                .unwrap()
                .push(json!({"type":"video","videoSlot":["eakos",0]}));
        }
        serve_tab(&listener, URL, bulk);
    });
    let slot = now.timestamp_millis();
    block_on(article_service().scheduled(
        &Batch::default(),
        data,
        None,
        super::scheduled_articles(data, slot)?,
    ))?;
    let old = article_service().detail(data, ID)?;
    assert_eq!(old.blocks[1].file.as_deref(), Some("图片/001.jpg"));
    assert_eq!(old.blocks[2].file.as_deref(), Some("视频/001.mp4"));
    assert_eq!(
        old.blocks[2].url.as_deref(),
        Some("https://video.twimg.com/fixture/first.mp4")
    );
    assert!(old.blocks[4].missing.is_some());
    let original = Path::new(&old.root).join(&old.relative);
    let snapshot = fs::read(original.join("视频/001.mp4"))?;
    let custom = SyncSettings {
        article_timeout_seconds: 1,
        video_max_mib: 36,
    };
    sync_settings::save(data, custom)?;
    fs::write(data.join("project/video-max-mib"), "36")?;
    fs::write(data.join("project/bulk"), "")?;
    let result = block_on(article_service().repair_media(data, None, ID, |_| {}, |_| true))?;
    assert_eq!(result.saved, 1);
    assert_eq!(
        article_service().detail(data, ID)?.blocks[4]
            .file
            .as_deref(),
        Some("视频/002.webm")
    );
    assert_eq!(fs::read(original.join("视频/001.mp4"))?, snapshot);
    assert_eq!(
        fs::read_to_string(data.join("project/calls"))?,
        "first.mp4\nsecond.webm\nsecond.webm\n"
    );
    assert!(!fs::read_to_string(original.join("原始数据.json"))?.contains("synthetic-private"));
    assert_eq!(
        fs::metadata(original.join("视频/002.webm"))?.len(),
        custom.video_max_bytes()
    );
    fs::remove_file(data.join("project/bulk"))?;
    sync_settings::save(
        data,
        SyncSettings {
            article_timeout_seconds: 450,
            ..custom
        },
    )?;
    // A larger setting must let a normal capture continue past the old 240s deadline.
    TEST_MEDIA_ELAPSED.set(Duration::from_secs(241));
    let resynced = block_on(article_service().resync_article(data, None, ID, |_| true))?;
    TEST_MEDIA_ELAPSED.set(Duration::ZERO);
    assert!(resynced.missing.is_empty());
    assert_ne!(resynced.article.relative, old.relative);
    assert_eq!(
        resynced.article.blocks[4].file.as_deref(),
        Some("视频/002.webm")
    );
    assert_eq!(fs::read(original.join("视频/001.mp4"))?, snapshot);
    assert_eq!(
        fs::read_to_string(data.join("project/calls"))?,
        "first.mp4\nsecond.webm\nsecond.webm\nfirst.mp4\nsecond.webm\n"
    );
    fs::write(data.join("project/limit"), "")?;
    let restricted = block_on(article_service().resync_article(data, None, ID, |_| true))?;
    assert!(restricted.restricted);
    assert_eq!(restricted.missing.len(), 2);
    assert!(restricted
        .missing
        .iter()
        .all(|reason| reason.contains("访问受限")));
    assert_eq!(
        fs::read_to_string(data.join("project/calls"))?
            .lines()
            .last(),
        Some("first.mp4")
    );
    assert_eq!(
        fs::read_to_string(data.join("project/calls"))?
            .lines()
            .count(),
        6
    );
    fs::remove_file(data.join("project/limit"))?;
    fs::write(data.join("project/bulk"), "")?;
    let bulk = block_on(article_service().resync_article(data, None, ID, |_| true))?;
    assert!(bulk.missing.is_empty());
    let archive = Path::new(&bulk.article.root).join(&bulk.article.relative);
    let saved: Vec<_> = bulk
        .article
        .blocks
        .iter()
        .filter_map(|b| b.file.as_ref())
        .collect();
    assert_eq!(saved.len(), 6);
    let mut total = 0;
    for block in saved {
        let len = fs::metadata(archive.join(block))?.len();
        assert_eq!(len, custom.video_max_bytes());
        total += len;
    }
    assert!(total > 160 * 1024 * 1024);
    assert_eq!(
        fs::read_to_string(data.join("project/calls"))?
            .lines()
            .count(),
        12
    );
    server.join().unwrap();
    Ok(())
}

#[test]
fn video_failure_uses_original_limit_and_mixed_repair_changes_only_the_successful_current_block(
) -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    project(data)?;
    follow_author(data)?;
    fs::write(data.join("project/known-size"), "")?;
    fs::write(data.join("project/unknown-size"), "")?;
    let listener = mock_browser(data)?;
    let now = chrono::Utc::now();
    let published =
        (now - chrono::Duration::days(10)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let server = std::thread::spawn(move || {
        serve_tab(
            &listener,
            "https://x.com/example_user/articles",
            column_page(&[(ID, &published)]),
        );
        for _ in 0..3 {
            serve_tab(&listener, URL, page(&published));
        }
    });
    let slot = now.timestamp_millis();
    block_on(article_service().scheduled(
        &Batch::default(),
        data,
        None,
        super::scheduled_articles(data, slot)?,
    ))?;
    let initial = article_service().detail(data, ID)?;
    let initial_version = article_service().versions(data, ID)?[0].version_id;
    let base = Path::new(&initial.root).join(&initial.relative);
    let raw_before = fs::read(base.join("原始数据.json"))?;
    let known = "视频大小 116.6 MiB，超过同步上限 32 MiB";
    let unknown = "视频超过同步上限 32 MiB";
    let assert_sources = |article: &crate::models::archive::Article, known: &str, unknown: &str| {
        assert_eq!(article.blocks[2].missing.as_deref(), Some(known));
        assert_eq!(article.blocks[4].missing.as_deref(), Some(unknown));
        for (position, path) in [(2, "first.mp4"), (4, "second.webm")] {
            assert_eq!(
                article.blocks[position].online_video_url,
                Some(format!("https://video.twimg.com/fixture/{path}"))
            );
        }
    };
    assert_sources(&initial, known, unknown);
    let batch = article_service().history_list(data)?.records[0].id;
    let first_reason = || -> ImportResult<String> {
        let attempts = article_service().details(data, batch)?;
        Ok(attempts[0].report.as_ref().unwrap().items[0].reason.clone())
    };
    assert_eq!(
        first_reason()?,
        format!("入库时缺失 2 项媒体（视频/001 未保存：{known}），可在任务中补采")
    );
    let change_limit = |limit| -> ImportResult<()> {
        sync_settings::save(
            data,
            SyncSettings {
                video_max_mib: limit,
                ..SyncSettings::default()
            },
        )?;
        fs::write(data.join("project/video-max-mib"), limit.to_string())?;
        Ok(())
    };
    change_limit(36)?;
    assert_sources(&article_service().detail(data, ID)?, known, unknown);
    let resynced = block_on(article_service().resync_article(data, None, ID, |_| true))?;
    let new_known = "视频大小 116.6 MiB，超过同步上限 36 MiB";
    let new_unknown = "视频超过同步上限 36 MiB";
    assert_sources(&resynced.article, new_known, new_unknown);
    assert_eq!(
        resynced.missing,
        [
            format!("视频/001 未保存：{new_known}"),
            format!("视频/002 未保存：{new_unknown}")
        ]
    );
    fs::remove_file(data.join("project/known-size"))?;
    change_limit(40)?;
    let repaired = block_on(article_service().repair_media(data, None, ID, |_| {}, |_| true))?;
    assert_eq!(repaired.saved, 1);
    assert_eq!(repaired.remaining, ["视频/002：视频超过同步上限 40 MiB"]);
    for current in [
        article_service().detail(data, ID)?,
        article_service().version_detail(data, ID, resynced.version_id)?,
    ] {
        assert!(current.blocks[2].missing.is_none());
        assert!(current.blocks[2].online_video_url.is_none());
        assert_eq!(current.blocks[4].missing.as_deref(), Some(new_unknown));
    }
    let archive = Path::new(&resynced.article.root).join(&resynced.article.relative);
    let current: Value = serde_json::from_slice(&fs::read(archive.join("原始数据.json"))?)?;
    assert!(current["blocks"][2].get("missing_reason").is_none());
    assert_eq!(current["blocks"][4]["missing_reason"], new_unknown);
    assert_eq!(article_service().list(data)?[0].missing, 1);
    assert_sources(
        &article_service().version_detail(data, ID, initial_version)?,
        known,
        unknown,
    );
    assert_eq!(fs::read(base.join("原始数据.json"))?, raw_before);
    assert!(first_reason()?.contains("视频/001 未保存：视频大小 116.6 MiB，超过同步上限 32 MiB"));
    server.join().unwrap();
    Ok(())
}

#[test]
fn unreadable_video_response_preserves_images_and_never_uses_dom_video_urls() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    follow_author(data)?;
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || {
        let mut row = page("2026-11-11T05:17:19Z");
        row["unreadable_response"] = json!(true);
        serve_tab(&listener, URL, row);
    });
    let collected = block_on(archive::collect(data, None, URL))?;
    assert_eq!(collected.missing.len(), 2);
    let article = article_service().detail(data, ID)?;
    assert_eq!(article.blocks[1].file.as_deref(), Some("图片/001.jpg"));
    for index in [2, 4] {
        assert!(article.blocks[index].url.is_none());
        assert!(article.blocks[index].file.is_none());
    }
    assert!(!data.join("x-article-video").exists());
    server.join().unwrap();
    Ok(())
}

#[test]
fn direct_dom_video_uses_the_project_when_article_response_is_unreadable() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    project(data)?;
    // This fixture makes the first attempt for second.webm fail; simulate a prior attempt.
    fs::write(data.join("project/calls"), "second.webm\n")?;
    follow_author(data)?;
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || {
        let mut row = page("2026-11-11T05:17:19Z");
        row["unreadable_response"] = json!(true);
        row["blocks"] = json!([
            {"type":"text","text":"开头"},
            {"type":"image","url":"https://pbs.twimg.com/media/NEW?format=jpg&name=small"},
            {"type":"video","url":"https://video.twimg.com/fixture/second.webm?tag=4"},
            {"type":"text","text":"结尾"}
        ]);
        serve_tab(&listener, URL, row);
    });
    let collected = block_on(archive::collect(data, None, URL))?;
    assert!(collected.missing.is_empty());
    let article = article_service().detail(data, ID)?;
    assert_eq!(article.blocks[1].file.as_deref(), Some("图片/001.jpg"));
    assert_eq!(article.blocks[2].file.as_deref(), Some("视频/001.webm"));
    assert_eq!(
        fs::read_to_string(data.join("project/calls"))?,
        "second.webm\nsecond.webm\n"
    );
    server.join().unwrap();
    Ok(())
}

#[test]
fn twenty_images_and_three_videos_repair_only_the_failed_video() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    project(data)?;
    follow_author(data)?;
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let mut row = page("2026-11-11T05:17:19Z");
            let article = &mut row["article_response"]["data"]
                ["threaded_conversation_with_injections_v2"][1]["tweet_results"]["result"]
                ["article"]["article_results"]["result"];
            article["content_state"]["entityMap"][2]["value"]["data"]["mediaItems"]
                .as_array_mut()
                .unwrap()
                .push(json!({"mediaId":"104"}));
            article["media_entities"].as_array_mut().unwrap().push(json!({
                "media_id":"104","media_info":{"__typename":"ApiVideo","variants":[
                    {"content_type":"video/mp4","bit_rate":2176000,"url":"https://video.twimg.com/fixture/third.mp4?tag=3"}
                ]}
            }));
            let mut blocks = vec![json!({"type":"text","text":"开头"})];
            for _ in 0..20 {
                blocks.push(json!({"type":"image","url":"https://pbs.twimg.com/media/NEW?format=jpg&name=small"}));
            }
            blocks.extend([
                json!({"type":"video","videoSlot":["eakos",0]}),
                json!({"type":"video","videoSlot":["1mjpg",0]}),
                json!({"type":"video","videoSlot":["1mjpg",1]}),
                json!({"type":"text","text":"结尾"}),
            ]);
            row["blocks"] = json!(blocks);
            serve_tab(&listener, URL, row);
        }
    });
    let collected = block_on(archive::collect(data, None, URL))?;
    assert_eq!(collected.missing.len(), 1);
    assert!(collected.missing[0].starts_with("视频/002"));
    let article = article_service().detail(data, ID)?;
    let folder = Path::new(&article.root).join(&article.relative);
    let mut images = Vec::new();
    for index in 1..=20 {
        let name = format!("图片/{index:03}.jpg");
        assert_eq!(article.blocks[index].file.as_deref(), Some(name.as_str()));
        images.push((name.clone(), fs::read(folder.join(name))?));
    }
    assert_eq!(article.blocks[21].file.as_deref(), Some("视频/001.mp4"));
    assert!(article.blocks[22].missing.is_some());
    assert_eq!(article.blocks[23].file.as_deref(), Some("视频/003.mp4"));
    let first = fs::read(folder.join("视频/001.mp4"))?;
    let third = fs::read(folder.join("视频/003.mp4"))?;
    assert_eq!(
        fs::read_to_string(data.join("project/calls"))?,
        "first.mp4\nsecond.webm\nthird.mp4\n"
    );
    let repaired = block_on(article_service().repair_media(data, None, ID, |_| {}, |_| true))?;
    assert_eq!(repaired.saved, 1);
    let article = article_service().detail(data, ID)?;
    assert_eq!(article.blocks[22].file.as_deref(), Some("视频/002.webm"));
    assert_eq!(fs::read(folder.join("视频/001.mp4"))?, first);
    assert_eq!(fs::read(folder.join("视频/003.mp4"))?, third);
    for (name, bytes) in images {
        assert_eq!(fs::read(folder.join(name))?, bytes);
    }
    assert_eq!(
        fs::read_to_string(data.join("project/calls"))?,
        "first.mp4\nsecond.webm\nthird.mp4\nsecond.webm\n"
    );
    server.join().unwrap();
    Ok(())
}

#[test]
fn last_video_exhausting_article_time_never_publishes_any_staged_media() -> ImportResult<()> {
    const PUBLISHED: &str = "2026-11-11T05:17:19Z";
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    project(data)?;
    follow_author(data)?;
    fs::write(data.join("project/slow"), "")?;
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || {
        serve_tab(&listener, URL, page(PUBLISHED));
        let mut seed = page(PUBLISHED);
        seed["unreadable_response"] = json!(true);
        serve_tab(&listener, URL, seed);
        for _ in 0..2 {
            serve_tab(&listener, URL, page(PUBLISHED));
        }
    });
    let with_limit = |run: &mut dyn FnMut() -> ImportResult<String>| {
        // Leave three seconds of the independent 600s repair budget.
        TEST_MEDIA_ELAPSED.set(Duration::from_secs(597));
        let result = run();
        TEST_MEDIA_ELAPSED.set(Duration::ZERO);
        result
    };
    let parent = data.join("采集数据/X/示例名");
    let calls = || fs::read_to_string(data.join("project/calls"));
    let find_timeout = |result: ImportResult<()>| -> ImportResult<String> {
        Ok(result
            .expect_err("deadline must fail the whole operation")
            .to_string())
    };
    sync_settings::save(
        data,
        SyncSettings {
            article_timeout_seconds: 3,
            ..SyncSettings::default()
        },
    )?;
    assert!(
        find_timeout(block_on(archive::collect(data, None, URL)).map(|_| ()))?
            .contains("超过 3 秒")
    );
    assert!(article_service().list(data)?.is_empty());
    assert_eq!(fs::read_dir(&parent)?.count(), 0);
    assert_eq!(calls()?, "first.mp4\nsecond.webm\n");

    assert_eq!(
        block_on(archive::collect(data, None, URL))?.missing.len(),
        2
    );
    let old = article_service().detail(data, ID)?;
    let path = Path::new(&old.root).join(&old.relative);
    let raw = fs::read(path.join("原始数据.json"))?;
    let versions = article_service().versions(data, ID)?.len();
    assert!(find_timeout(
        block_on(article_service().resync_article(data, None, ID, |_| true)).map(|_| ())
    )?
    .contains("超过 3 秒"));
    assert_eq!(article_service().versions(data, ID)?.len(), versions);
    assert_eq!(fs::read_dir(&parent)?.count(), 1);
    assert!(article_service().detail(data, ID)? == old);
    assert_eq!(calls()?, "first.mp4\nsecond.webm\nfirst.mp4\nsecond.webm\n");

    assert!(with_limit(&mut || find_timeout(
        block_on(article_service().repair_media(data, None, ID, |_| {}, |_| true)).map(|_| ())
    ))?
    .contains("补采媒体超时（超过 600 秒）"));
    assert_eq!(
        calls()?,
        "first.mp4\nsecond.webm\nfirst.mp4\nsecond.webm\nfirst.mp4\nsecond.webm\n"
    );
    assert!(article_service().detail(data, ID)? == old);
    assert_eq!(fs::read(path.join("原始数据.json"))?, raw);
    assert_eq!(fs::read_dir(path.join("视频"))?.count(), 0);
    assert!(!fs::read_dir(&path)?
        .filter_map(Result::ok)
        .any(|e| e.file_name().to_string_lossy().starts_with(".补采-")));
    server.join().unwrap();
    Ok(())
}

#[test]
fn a_failed_video_setup_is_not_repeated_and_does_not_skip_the_following_image() -> ImportResult<()>
{
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    project(data)?;
    follow_author(data)?;
    fs::write(data.join("project/setup-fails"), "")?;
    // The existing interpreter fails the readiness check, and venv cannot replace this directory.
    fs::create_dir(data.join("x-article-video/venv/pyvenv.cfg"))?;
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || {
        let mut row = page("2026-11-11T05:17:19Z");
        let blocks = row["blocks"].as_array_mut().unwrap();
        let image = blocks.remove(1);
        blocks.push(json!({"type":"video","videoSlot":["eakos",0]}));
        blocks.push(image);
        serve_tab(&listener, URL, row.clone());
        serve_tab(&listener, URL, row);
    });
    let collected = block_on(archive::collect(data, None, URL))?;
    assert_eq!(collected.missing.len(), 3);
    assert!(collected
        .missing
        .iter()
        .all(|reason| reason.contains("初始化视频下载环境失败")));
    assert_eq!(
        article_service()
            .detail(data, ID)?
            .blocks
            .last()
            .unwrap()
            .file
            .as_deref(),
        Some("图片/001.jpg")
    );
    assert_eq!(
        fs::read_to_string(data.join("project/checks"))?,
        "attempt\n"
    );
    assert!(!data.join("project/calls").exists());
    let repair = block_on(article_service().repair_media(data, None, ID, |_| {}, |_| true))?;
    assert_eq!(repair.remaining.len(), 3);
    assert_eq!(
        fs::read_to_string(data.join("project/checks"))?,
        "attempt\nattempt\n"
    );
    server.join().unwrap();
    Ok(())
}

#[test]
fn desktop_shutdown_cancels_video_install_and_download_and_cleans_staged_archives(
) -> ImportResult<()> {
    const PHASE: &str = "SOCIAL_TEST_ARTICLE_EXIT_PHASE";
    if let Some(phase) = std::env::var_os(PHASE) {
        // The desktop shutdown latch is irreversible. Exercise the real service
        // in a fresh process for each phase without cancelling parallel tests.
        let tmp = tempfile::tempdir()?;
        let data = tmp.path();
        project(data)?;
        follow_author(data)?;
        let marker = data.join("project/started");
        let leak = data.join("project/leaked");
        let stall = data.join("project/stall");
        let shell = format!(
            r#"#!/bin/sh
(sleep 2; touch '{leak}') &
printf '%s %s\n' "$$" "$!" > '{marker}'
wait
"#,
            leak = leak.display(),
            marker = marker.display()
        );
        fs::write(&stall, &shell)?;
        fs::set_permissions(&stall, fs::Permissions::from_mode(0o700))?;
        if phase == "install" {
            fs::remove_file(data.join("x-article-video/venv/bin/yt-dlp"))?;
            fs::write(data.join("project/exit-install"), "")?;
            let python3 = Path::new(&std::env::var_os("SOCIAL_TEST_ARTICLE_EXIT_BIN").unwrap())
                .join("python3");
            fs::write(
                &python3,
                "#!/bin/sh\n[ \"$3\" = -m ] && [ \"$4\" = venv ]\n",
            )?;
            fs::set_permissions(python3, fs::Permissions::from_mode(0o700))?;
        } else {
            fs::write(data.join("project/exit-download"), "")?;
        }
        let listener = mock_browser(data)?;
        let closed = data.join("project/closed-target");
        let mut row = page("2026-11-11T05:17:19Z");
        row["closed_marker"] = json!(closed);
        let server = std::thread::spawn(move || serve_tab(&listener, URL, row));
        std::thread::scope(|scope| -> ImportResult<()> {
            let job = scope.spawn(|| block_on(archive::collect(data, None, URL)));
            let limit = Instant::now() + Duration::from_secs(5);
            let pids = loop {
                if let Ok(value) = fs::read_to_string(&marker) {
                    if value.ends_with('\n') {
                        break value;
                    }
                }
                assert!(
                    Instant::now() < limit,
                    "video phase {phase:?} did not start"
                );
                std::thread::sleep(Duration::from_millis(20));
            };
            let parent = data.join("采集数据/X/示例名");
            let stage = fs::read_dir(&parent)?.next().unwrap()?.path();
            let scratch = stage.join(".x-video-download");
            assert_eq!(
                scratch.join("media.mp4.part").is_file(),
                phase == "download"
            );
            assert!(
                article_service().shutdown_x_article_jobs(),
                "exit did not observe cleanup"
            );
            // Check cleanup before joining; the exit hook's wait must be sufficient on its own.
            assert_eq!(fs::read_to_string(&closed)?, "owned");
            assert!(!scratch.exists());
            assert_eq!(fs::read_dir(&parent)?.count(), 0);
            assert!(job
                .join()
                .unwrap()
                .err()
                .expect("shutdown failed to cancel collection")
                .to_string()
                .contains("客户端正在退出"));
            assert!(article_service().list(data)?.is_empty());
            std::thread::sleep(Duration::from_secs(2));
            assert!(!leak.exists(), "a descendant survived the desktop shutdown");
            #[cfg(target_os = "linux")]
            for pid in pids.split_whitespace() {
                if let Ok(status) = fs::read_to_string(format!("/proc/{pid}/stat")) {
                    assert_eq!(status.rsplit_once(") ").unwrap().1.as_bytes()[0], b'Z');
                }
            }
            #[cfg(not(target_os = "linux"))]
            assert!(!pids.is_empty());
            Ok(())
        })?;
        server.join().unwrap();
        return Ok(());
    }
    for phase in ["install", "download"] {
        let bin = tempfile::tempdir()?;
        let mut child = Command::new(std::env::current_exe()?);
        let path = std::env::var_os("PATH").unwrap_or_default();
        child.env("PATH", std::env::join_paths(std::iter::once(bin.path().into()).chain(std::env::split_paths(&path)))?)
            .env(PHASE, phase)
            .env("SOCIAL_TEST_ARTICLE_EXIT_BIN", bin.path())
            .args(["--exact", "services::archive::online::tests::video::desktop_shutdown_cancels_video_install_and_download_and_cleans_staged_archives"]);
        let output = child.output()?;
        assert!(
            output.status.success(),
            "{phase}: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(())
}

#[test]
fn a_single_video_timeout_does_not_archive_its_partial_file_or_skip_the_following_image(
) -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    project(data)?;
    follow_author(data)?;
    fs::write(data.join("project/request-timeout"), "")?;
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || {
        let mut row = page("2026-11-11T05:17:19Z");
        let blocks = row["blocks"].as_array_mut().unwrap();
        blocks.pop();
        let image = blocks.remove(1);
        blocks.push(image);
        serve_tab(&listener, URL, row);
    });
    let result = block_on(archive::collect(data, None, URL))?;
    assert_eq!(
        result.missing,
        ["视频/001 未保存：下载超时（连续 20 秒未收到数据）"]
    );
    assert_eq!(
        fs::read_to_string(data.join("project/calls"))?,
        "first.mp4\n"
    );
    let article = article_service().detail(data, ID)?;
    let path = Path::new(&article.root).join(&article.relative);
    assert!(path.join("图片/001.jpg").is_file());
    assert_eq!(fs::read_dir(path.join("视频"))?.count(), 0);
    assert!(!path.join(".x-video-download").exists());
    server.join().unwrap();
    Ok(())
}
