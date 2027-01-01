use super::{article_service, ArticleService};
use super::{db, mock_browser, run_with_cdp, serve_tab, ImportResult, ID, URL};
use crate::{
    models::archive::{MediaRepair, RepairProgress},
    services::archive,
};

async fn repair_media(data: &Path, port: Option<&Path>, id: &str) -> ImportResult<MediaRepair> {
    article_service()
        .repair_media(data, port, id, |_| {}, |_| true)
        .await
}
use serde_json::{json, Value};
use std::{fs, path::Path};
use tauri::async_runtime::block_on;

pub(super) fn page() -> Value {
    json!({"url":URL,"published":"2026-11-11T05:17:19Z","title":"合成 / 标题","complete":true,"body":"开头\n结尾",
        "blocks":[{"type":"text","text":"开头"},{"type":"image","url":"https://pbs.twimg.com/media/NEW?format=jpg&name=small"},{"type":"text","text":"结尾"}],
        "metrics":{},"links":[],"download":{"data":"/9j/2Q=="}})
}

#[test]
fn recover_missing_url_without_changing_text_or_snapshots() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    run_with_cdp(data, false)?;
    article_service().set_favorite(data, ID, true)?;
    let old = article_service().detail(data, ID)?;
    let dir = Path::new(&old.root).join(&old.relative);
    let raw = || -> ImportResult<Value> {
        Ok(serde_json::from_slice(&fs::read(
            dir.join("原始数据.json"),
        )?)?)
    };
    let before = raw()?;
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || serve_tab(&listener, URL, page()));
    let mut events = vec![];
    let result = block_on(article_service().repair_media(
        data,
        None,
        ID,
        |event| events.push(event),
        |_| true,
    ))?;
    assert_eq!(
        events,
        [
            RepairProgress::Connecting,
            RepairProgress::Verifying,
            RepairProgress::Downloading {
                done: 0,
                total: 1,
                failed: 0,
                item: "图片/001".into()
            },
            RepairProgress::Saving {
                downloaded: 1,
                total: 1
            }
        ]
    );
    server.join().unwrap();
    assert_eq!(result.saved, 1);
    assert!(result.remaining.is_empty());
    let after = raw()?;
    for key in ["title", "body", "collected", "metrics", "published"] {
        assert_eq!(before[key], after[key]);
    }
    assert_eq!(after["missing"], json!([]));
    assert!(fs::read_to_string(dir.join("原文.md"))?.contains("![图片](图片/001.jpg)"));
    assert!(dir.join("图片/001.jpg").is_file());
    let rows = article_service().list(data)?;
    assert!(rows[0].favorite && rows[0].managed && rows[0].missing == 0);
    assert_eq!(article_service().detail(data, ID)?.body, old.body);
    assert_eq!(
        block_on(article_service().repair_media(data, None, ID, |_| panic!("no work"), |_| true))?
            .saved,
        0
    );
    assert_eq!(
        db::open(data)?.query_row("SELECT count(*) FROM metric_snapshots", [], |r| r
            .get::<_, i64>(0))?,
        1
    );
    Ok(())
}

#[test]
fn progress_counts_failed_items_and_continues_to_next_download() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    super::follow_author(tmp.path())?;
    let data = tmp.path();
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || {
        let mut initial = page();
        initial["blocks"].as_array_mut().unwrap().push(
            json!({"type":"image","url":"https://pbs.twimg.com/media/NEW2?format=jpg&name=small"}),
        );
        initial["download"] = json!({"reason":"下载超时"});
        serve_tab(&listener, URL, initial.clone());
        serve_tab(&listener, "data:text/html,<title>Media</title>", initial);
    });
    block_on(archive::collect(data, None, URL))?;
    let mut events = vec![];
    let result = block_on(article_service().repair_media(
        data,
        None,
        ID,
        |event| events.push(event),
        |_| true,
    ))?;
    server.join().unwrap();
    assert_eq!(result.remaining.len(), 2);
    assert_eq!(
        events,
        [
            RepairProgress::Connecting,
            RepairProgress::Downloading {
                done: 0,
                total: 2,
                failed: 0,
                item: "图片/001".into()
            },
            RepairProgress::Downloading {
                done: 1,
                total: 2,
                failed: 1,
                item: "图片/002".into()
            }
        ]
    );
    Ok(())
}

#[test]
fn reject_changed_layout_and_preserve_local_edits() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    run_with_cdp(data, false)?;
    let old = article_service().detail(data, ID)?;
    let dir = Path::new(&old.root).join(&old.relative);
    let mut changed = page();
    changed["blocks"][0]["text"] = json!("别的文章");
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || serve_tab(&listener, URL, changed));
    assert!(block_on(repair_media(data, None, ID))
        .err()
        .unwrap()
        .to_string()
        .contains("图文顺序"));
    server.join().unwrap();
    fs::write(dir.join("原文.md"), "用户笔记")?;
    assert!(block_on(repair_media(data, None, ID)).is_err());
    assert_eq!(fs::read_to_string(dir.join("原文.md"))?, "用户笔记");
    assert_eq!(article_service().list(data)?[0].missing, 1);
    Ok(())
}

#[test]
fn known_url_avoids_post_and_conflict_does_not_overwrite_media() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    super::follow_author(tmp.path())?;
    let data = tmp.path();
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || {
        let mut initial = page();
        initial["download"] = json!({"reason":"下载超时"});
        initial["initial"] = json!(true);
        initial["blocks"].as_array_mut().unwrap().insert(
            1,
            json!({"type":"image","url":"https://pbs.twimg.com/media/KEEP?format=jpg&name=small"}),
        );
        serve_tab(&listener, URL, initial);
        for _ in 0..3 {
            serve_tab(&listener, "data:text/html,<title>Media</title>", page());
        }
    });
    let collected = block_on(crate::services::archive::collect(data, None, URL))?;
    assert!(collected.missing[0].contains("超时"));
    let old = article_service().detail(data, ID)?;
    let dir = Path::new(&old.root).join(&old.relative);
    let kept = dir.join("图片/001.jpg");
    let original = fs::read(&kept)?;
    let file = dir.join("图片/002.jpg");
    fs::write(&file, "mine")?;
    assert!(block_on(repair_media(data, None, ID)).is_err());
    assert_eq!(fs::read_to_string(&file)?, "mine");
    assert_eq!(article_service().list(data)?[0].missing, 1);
    fs::remove_file(&file)?;
    // Force COMMIT (not the UPDATE) to fail after publishing files.
    let db = db::open(data)?;
    db.execute_batch("CREATE TABLE fail_commit (id TEXT REFERENCES articles(article_id) DEFERRABLE INITIALLY DEFERRED);
        CREATE TRIGGER fail_repair AFTER UPDATE ON blocks BEGIN INSERT INTO fail_commit VALUES('unknown'); END;")?;
    let before = fs::read(dir.join("原始数据.json"))?;
    let md = fs::read(dir.join("原文.md"))?;
    assert!(block_on(repair_media(data, None, ID)).is_err());
    assert!(!file.exists());
    assert_eq!(fs::read(dir.join("原始数据.json"))?, before);
    assert_eq!(fs::read(dir.join("原文.md"))?, md);
    assert_eq!(article_service().list(data)?[0].missing, 1);
    db.execute_batch("DROP TRIGGER fail_repair")?;
    assert_eq!(block_on(repair_media(data, None, ID))?.saved, 1);
    assert_eq!(fs::read(kept)?, original);
    server.join().unwrap();
    Ok(())
}
