use super::*;
use crate::{
    db,
    services::archive::{article_service, ArticleService, ScheduledRun},
};
use serde_json::json;
use std::fs;

mod batch;
mod batch_media;
mod empty_body;
mod metrics_review;
mod paywall;
mod repair_media;
mod reporting;
mod resync;
#[cfg(unix)]
mod video;

const URL: &str = "https://x.com/example_user/status/1111111111111111111";
const ID: &str = "1111111111111111111";

fn column_page(candidates: &[(&str, &str)]) -> serde_json::Value {
    let tweets: Vec<_> = candidates
        .iter()
        .map(|(id, published)| {
            let time = chrono::DateTime::parse_from_rfc3339(published).unwrap();
            json!({"__typename":"Tweet", "rest_id":id,
            "legacy":{"created_at":time.format("%a %b %d %T %z %Y").to_string()},
            "article":{"article_results":{"result":{"title":"预览"}}}})
        })
        .collect();
    json!({"tweets":tweets,"empty":false,"loading":false})
}

fn scheduled_articles(data: &Path, slot: i64) -> ImportResult<ScheduledRun> {
    Ok(ScheduledRun {
        settings: browser::load(data)?,
        slot,
        latest_slot: |_| Ok(None),
    })
}

fn follow_author(data: &Path) -> ImportResult<i64> {
    crate::services::account::follow(data, "https://x.com/example_user", "示例名", "")
}

#[test]
fn both_entry_points_reject_unknown_authors_before_io() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    // An invalid configuration would mask the eligibility error if read first.
    fs::write(data.join("browser.json"), "{")?;
    let url = "https://x.com/unknown_404/status/123";
    let single = tauri::async_runtime::block_on(collect(data, None, url));
    let author = tauri::async_runtime::block_on(article_service().sync_author(
        data,
        None,
        "unknown_404",
        0..=1,
        |_| panic!("rejected accounts must not start discovery"),
    ));
    for error in [single.err(), author.err()] {
        assert_eq!(error.unwrap().to_string(), "作者不在 X 关注名单中");
    }
    assert!(!data.join("采集数据").exists());
    let id = follow_author(data)?;
    crate::services::account::set_collection_enabled(data, id, false)?;
    let single = tauri::async_runtime::block_on(collect(data, None, URL));
    let author = tauri::async_runtime::block_on(article_service().sync_author(
        data,
        None,
        "example_user",
        0..=1,
        |_| panic!(),
    ));
    for error in [single.err(), author.err()] {
        assert_eq!(error.unwrap().to_string(), "该作者已暂停采集");
    }
    let tasks = article_service().history_list(data)?;
    assert!(tasks.records.is_empty());
    assert_eq!(tasks.operations.len(), 4);
    for kind in ["article", "author"] {
        assert_eq!(
            tasks
                .operations
                .iter()
                .filter(|op| op.kind == kind && op.outcome == "failed" && op.message.is_some())
                .count(),
            2
        );
    }
    Ok(())
}

#[test]
fn normalizes_links_and_rejects_other_destinations() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    follow_author(dir.path())?;
    let parsed = target(dir.path(), &format!("  {URL}?s=20#share  "))?;
    assert_eq!(parsed.id, ID);
    assert_eq!(parsed.name, "示例名");
    assert_eq!(parsed.url, URL);
    for invalid in [
        "http://x.com/example_user/status/123",
        "https://x.com/unknown_404/status/123",
        "https://x.com/example_user",
        "https://x.com.evil.test/example_user/status/123",
        "https://secret@x.com/example_user/status/123",
        "https://x.com:8443/example_user/status/123",
    ] {
        assert!(target(dir.path(), invalid).is_err());
    }
    Ok(())
}

use crate::services::archive::{mock_browser, serve_tab};
fn run_with_cdp(data: &Path, denied: bool) -> ImportResult<Collected> {
    follow_author(data)?;
    let listener = mock_browser(data)?;
    let row = if denied {
        json!({"error":"需要登录", "blocked":true})
    } else {
        json!({
            "url":URL, "published":"2026-11-11T05:17:19Z", "title":"合成 / 标题", "complete":true,
            "body":"开头\n结尾", "metrics":{"原始互动":"24 replies, 47 reposts, 222 likes, 329 bookmarks, 30930 views"},
            "blocks":[{"type":"text","text":"开头"},{"type":"image","url":""},{"type":"text","text":"结尾"}],"links":[]
        })
    };
    let server = std::thread::spawn(move || serve_tab(&listener, URL, row));
    let result = tauri::async_runtime::block_on(collect(data, None, URL));
    server.join().unwrap();
    result
}

#[test]
fn url_to_inbox_and_duplicate_without_browser() -> ImportResult<()> {
    let temp = tempfile::tempdir()?;
    let data = temp.path();
    let result = run_with_cdp(data, false)?;
    assert!(!data.join("采集失败截图").exists());
    assert_eq!(result.id, ID);
    assert!(!result.existing);
    assert_eq!(result.missing.len(), 1);
    let db = db::open(data)?;
    let article = article_service().detail(data, ID)?;
    assert_eq!(article.blocks.len(), 3);
    assert!(article.blocks[1].missing.is_some());
    assert_eq!(article.relative, "示例名/2026-11-11_05-17-19-合成 _ 标题");
    let dir = Path::new(&article.root).join(&article.relative);
    assert!(dir.join("原始数据.json").is_file());
    assert!(fs::read_to_string(dir.join("原文.md"))?.contains("（图片未保存）"));
    article_service().set_favorite(data, ID, true)?;
    assert!(tauri::async_runtime::block_on(collect(data, None, URL))?.existing);
    let rows = article_service().list(data)?;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].favorite);
    let counts: (i64, i64) = db.query_row(
        "SELECT count(*),max(views) FROM metric_snapshots",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    assert_eq!(counts, (1, 30930));
    Ok(())
}

#[test]
fn failed_snapshot_rolls_back_article_and_published_files() -> ImportResult<()> {
    let temp = tempfile::tempdir()?;
    let data = temp.path();
    db::open(data)?.execute_batch(
        "CREATE TRIGGER reject_snapshot BEFORE INSERT ON metric_snapshots
         BEGIN SELECT RAISE(ABORT, 'snapshot rejected'); END;",
    )?;
    let error = run_with_cdp(data, false).err().unwrap();
    assert!(error.to_string().contains("snapshot rejected"));
    assert!(article_service().list(data)?.is_empty());
    assert_eq!(fs::read_dir(data.join("采集数据/X/示例名"))?.count(), 0);
    Ok(())
}

#[test]
fn login_failure_closes_only_our_tab_and_publishes_nothing() -> ImportResult<()> {
    let temp = tempfile::tempdir()?;
    let data = temp.path();
    let error = run_with_cdp(data, true).err().unwrap();
    assert!(error.is::<crate::models::archive::Interruption>());
    assert_eq!(error.to_string(), "需要登录");
    let shot = fs::read_dir(data.join("采集失败截图"))?.next().unwrap()?;
    assert!(shot.file_name().to_string_lossy().contains(ID));
    assert_eq!(fs::read(shot.path())?, [0xff, 0xd8, 0xff, 0xd9]);
    assert!(article_service().list(data)?.is_empty());
    assert_eq!(fs::read_dir(data.join("采集数据/X/示例名"))?.count(), 0);
    Ok(())
}
