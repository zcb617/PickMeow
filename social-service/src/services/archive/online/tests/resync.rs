use super::{article_service, ArticleService};
use super::{
    db, follow_author, mock_browser, run_with_cdp, serve_tab, Batch, ImportResult, ID, URL,
};
use crate::{
    models::batch::Trigger,
    services::{account, archive::collect},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::json;
use std::{fs, path::Path};
use tauri::async_runtime::block_on;

const PNG_A: &[u8] = include_bytes!("../../../../../../desktop/src-tauri/icons/icon.png");
const JPG_A: &[u8] =
    b"\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00\xff\xd9";
const JPG_B: &[u8] =
    b"\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01\x01\x00\x00\x02\x00\x02\x00\x00\xff\xd9";
const GIF_B: &[u8] = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";

fn page_v1() -> serde_json::Value {
    json!({
        "url": URL,
        "published": "2026-11-11T05:17:19Z",
        "title": "第一版标题",
        "complete": true,
        "body": "第一版开头\n第一版结尾",
        "cover": "https://pbs.twimg.com/media/NEW_COVER?format=jpg&name=small",
        "metrics": {"原始互动": "24 replies, 47 reposts, 222 likes, 329 bookmarks, 30930 views"},
        "blocks": [
            {"type": "text", "text": "第一版开头"},
            {"type": "image", "url": "https://pbs.twimg.com/media/NEW_IMG?format=jpg&name=small"},
            {"type": "text", "text": "第一版结尾"}
        ],
        "links": [],
        "download": {"data": STANDARD.encode(JPG_A)}
    })
}

fn page_v2_changed(missing_image: bool) -> serde_json::Value {
    let mut blocks = vec![
        json!({"type":"text","text":"第二版全新开头","format":[{"kind":"heading2","runs":[
            {"text":"第二版","bold":true,"link":"https://example.com/doc"},
            {"text":" 全新开头","italic":true,"link":"https://user:pass@example.com/"}]}]}),
        json!({"type": "image", "url": "https://pbs.twimg.com/media/NEW_IMG2?format=jpg&name=small"}),
        json!({"type":"text","text":"第二版补充段落","format":[{"kind":"quote","runs":[{"text":"不一致"}]}]}),
    ];
    if missing_image {
        blocks.push(json!({"type": "image", "url": ""}));
    }
    json!({
        "url": URL,
        "published": "2026-11-11T05:17:19Z",
        "title": "第二版标题",
        "complete": true,
        "body": "第二版全新开头\n第二版补充段落",
        "cover": "https://pbs.twimg.com/media/NEW_COVER2?format=gif&name=small",
        "metrics": {"原始互动": "999 replies, 999 reposts, 999 likes, 999 bookmarks, 99999 views"},
        "blocks": blocks,
        "links": [],
        "download": {"data": STANDARD.encode(GIF_B)}
    })
}

fn count_dirs(path: &Path) -> usize {
    fs::read_dir(path)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_type().unwrap().is_dir() && !e.file_name().to_string_lossy().starts_with('.')
        })
        .count()
}

#[test]
fn same_content_multiple_resyncs_keep_unique_archives_shared_state_and_survive_restart(
) -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    run_with_cdp(data, false)?;
    article_service().set_favorite(data, ID, true)?;
    let v1_detail = article_service().detail(data, ID)?;
    let v1_dir = Path::new(&v1_detail.root).join(&v1_detail.relative);
    let v1_json_before = fs::read(v1_dir.join("原始数据.json"))?;
    let v1_md_before = fs::read(v1_dir.join("原文.md"))?;
    let metrics_before = article_service().history(data, ID)?;

    let listener = mock_browser(data)?;
    let same = json!({
        "url": URL,
        "published": "2026-11-11T05:17:19Z",
        "title": "合成 / 标题",
        "complete": true,
        "body": "开头\n结尾",
        "metrics": {"原始互动": "99 likes, 99999 views"},
        "blocks": [
            {"type": "text", "text": "开头"},
            {"type": "image", "url": ""},
            {"type": "text", "text": "结尾"}
        ],
        "links": []
    });
    let server = std::thread::spawn(move || {
        serve_tab(&listener, URL, same.clone());
        serve_tab(&listener, URL, same);
    });
    let r2 = block_on(article_service().resync_article(data, None, ID, |_| true))?;
    let r3 = block_on(article_service().resync_article(data, None, ID, |_| true))?;
    server.join().unwrap();

    assert_ne!(r2.version_id, r3.version_id);
    assert_eq!(r3.versions.len(), 3);
    assert!(r3.versions[0].is_latest);
    assert_eq!(r3.versions[0].version_id, r3.version_id);
    assert!(!r3.versions[1].is_latest);
    assert!(!r3.versions[2].is_latest);
    // Ordered newest pull time first.
    assert!(r3.versions[0].collected_ms >= r3.versions[1].collected_ms);
    assert!(r3.versions[1].collected_ms >= r3.versions[2].collected_ms);

    // Original archive untouched; 3 independent version directories exist.
    assert_eq!(fs::read(v1_dir.join("原始数据.json"))?, v1_json_before);
    assert_eq!(fs::read(v1_dir.join("原文.md"))?, v1_md_before);
    assert_eq!(count_dirs(&data.join("采集数据/X/示例名")), 3);

    // Single library entry, shared favorites, untouched metric history.
    let rows = article_service().list(data)?;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].favorite);
    assert_eq!(article_service().search(data, "合成")?.len(), 1);
    assert_eq!(
        serde_json::to_value(article_service().history(data, ID)?)?,
        serde_json::to_value(&metrics_before)?
    );

    // Ordinary single-URL collect keeps dedupe semantics without creating v4.
    assert!(block_on(collect(data, None, URL))?.existing);
    assert_eq!(article_service().versions(data, ID)?.len(), 3);

    // Simulated restart: startup + fresh read preserves all versions, favorites and metrics.
    drop(db::startup(data)?);
    let reopened = article_service().versions(data, ID)?;
    assert_eq!(reopened.len(), 3);
    assert!(reopened[0].is_latest);
    assert!(article_service().list(data)?[0].favorite);
    assert_eq!(
        serde_json::to_value(article_service().history(data, ID)?)?,
        serde_json::to_value(&metrics_before)?
    );

    // Manual task history records both resyncs cleanly.
    let ops = article_service().history_list(data)?.operations;
    assert_eq!(
        ops.iter()
            .filter(|op| op.kind == "article" && op.summary.contains("重新同步"))
            .count(),
        2
    );
    Ok(())
}

#[test]
fn changed_content_media_switch_and_repair_never_mutate_old_version() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    follow_author(data)?;
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || {
        serve_tab(&listener, URL, page_v1());
        serve_tab(&listener, URL, page_v2_changed(true));
        serve_tab(
            &listener,
            URL,
            json!({
                "url": URL,
                "published": "2026-11-11T05:17:19Z",
                "title": "第二版标题",
                "complete": true,
                "body": "第二版全新开头\n第二版补充段落",
                "blocks": [
                    {"type": "text", "text": "第二版全新开头"},
                    {"type": "image", "url": "https://pbs.twimg.com/media/NEW_IMG2?format=jpg&name=small"},
                    {"type": "text", "text": "第二版补充段落"},
                    {"type": "image", "url": "https://pbs.twimg.com/media/NEW_IMG3?format=jpg&name=small"}
                ],
                "metrics": {},
                "links": [],
                "download": {"data": STANDARD.encode(JPG_B)}
            }),
        );
        serve_tab(
            &listener,
            URL,
            json!({"url": URL, "metrics": {"浏览": "40000", "点赞": 333}}),
        );
    });

    block_on(collect(data, None, URL))?;
    let v1_list = article_service().versions(data, ID)?;
    assert_eq!(v1_list.len(), 1);
    let v1_id = v1_list[0].version_id;
    let v1_dir = {
        let a = article_service().detail(data, ID)?;
        Path::new(&a.root).join(&a.relative)
    };
    let v1_json_before = fs::read(v1_dir.join("原始数据.json"))?;

    let resynced = block_on(article_service().resync_article(data, None, ID, |_| true))?;
    let v2_id = resynced.version_id;
    assert_eq!(resynced.missing.len(), 1);
    assert_eq!(resynced.versions.len(), 2);

    // Latest view & search reflect V2; switching to V1 returns exact V1 text & media without changing latest.
    assert_eq!(article_service().list(data)?[0].title, "第二版标题");
    assert_eq!(article_service().search(data, "第二版")?.len(), 1);
    assert!(article_service().search(data, "第一版")?.is_empty());
    let latest = article_service().detail(data, ID)?;
    assert_eq!(latest.title, "第二版标题");
    assert_eq!(latest.blocks[0].text.as_deref(), Some("第二版全新开头"));
    let format = latest.blocks[0].format.as_ref().unwrap();
    assert_eq!(
        format[0].runs[0].link.as_deref(),
        Some("https://example.com/doc")
    );
    assert!(format[0].runs[0].bold);
    assert!(format[0].runs[1].italic);
    assert!(format[0].runs[1].link.is_none());
    assert!(latest.blocks[2].format.is_none());
    assert_eq!(latest.blocks[2].text.as_deref(), Some("第二版补充段落"));
    assert_eq!(&resynced.article.blocks[0].format, &latest.blocks[0].format);
    let dir = Path::new(&latest.root).join(&latest.relative);
    let raw: serde_json::Value = serde_json::from_slice(&fs::read(dir.join("原始数据.json"))?)?;
    assert_eq!(raw["blocks"][0]["format"], serde_json::to_value(format)?);
    assert!(raw["blocks"][2].get("format").is_none());
    assert!(fs::read_to_string(dir.join("原文.md"))?.contains(
        "\n## [**第二版**](<https://example.com/doc>) *全新开头*\n\n![图片](图片/001.gif)\n\n第二版补充段落\n"
    ));
    assert_eq!(article_service().cover(data, ID)?.as_deref(), Some(GIF_B));
    assert_eq!(article_service().media(data, ID, 1)?, GIF_B);

    let old = article_service().version_detail(data, ID, v1_id)?;
    assert_eq!(old.title, "第一版标题");
    assert_eq!(old.blocks[0].text.as_deref(), Some("第一版开头"));
    assert!(old.blocks[0].format.is_none());
    assert_eq!(
        &article_service().version_detail(data, ID, v2_id)?.blocks[0].format,
        &latest.blocks[0].format
    );
    assert_eq!(
        article_service().version_cover(data, ID, v1_id)?.as_deref(),
        Some(JPG_A)
    );
    assert_eq!(article_service().version_media(data, ID, v1_id, 1)?, JPG_A);
    assert_eq!(
        article_service().version_cover(data, ID, v2_id)?.as_deref(),
        Some(GIF_B)
    );
    assert_eq!(article_service().version_media(data, ID, v2_id, 1)?, GIF_B);

    // Cross-article version access is rejected.
    assert!(article_service()
        .version_detail(data, "999", v1_id)
        .is_err());
    assert!(article_service().version_cover(data, "999", v1_id).is_err());
    assert!(article_service()
        .version_media(data, "999", v1_id, 1)
        .is_err());

    // Viewing v1 never moved latest pointer.
    let current = article_service().versions(data, ID)?;
    assert!(current[0].is_latest && current[0].version_id == v2_id);
    assert!(!current[1].is_latest && current[1].version_id == v1_id);

    // Repairing missing media updates ONLY latest (v2), creates NO new version, leaves v1 untouched.
    let repaired = block_on(article_service().repair_media(data, None, ID, |_| {}, |_| true))?;
    assert_eq!(repaired.saved, 1);
    assert!(repaired.remaining.is_empty());
    assert_eq!(article_service().versions(data, ID)?.len(), 2);
    assert_eq!(article_service().versions(data, ID)?[0].missing, 0);
    assert_eq!(
        &article_service().detail(data, ID)?.blocks[0].format,
        &latest.blocks[0].format
    );
    assert_eq!(
        &article_service().version_detail(data, ID, v2_id)?.blocks[0].format,
        &latest.blocks[0].format
    );
    assert_eq!(article_service().version_media(data, ID, v2_id, 3)?, JPG_B);
    assert_eq!(fs::read(v1_dir.join("原始数据.json"))?, v1_json_before);

    // Manual metric sync does NOT create a new content version.
    let hist = block_on(article_service().sync_one(data, None, ID, |_| true))?;
    server.join().unwrap();
    assert_eq!(hist.rows.len(), 2);
    assert_eq!(article_service().versions(data, ID)?.len(), 2);
    Ok(())
}

#[test]
fn paused_and_unfollowed_author_resync_keeps_switch_and_checkpoint() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    let author_id = follow_author(data)?;
    let listener = mock_browser(data)?;
    let p1 = page_v1();
    let p2 = page_v2_changed(false);
    let server = std::thread::spawn(move || {
        serve_tab(&listener, URL, p1.clone());
        serve_tab(&listener, URL, p2.clone());
        serve_tab(&listener, URL, p2);
    });

    block_on(collect(data, None, URL))?;
    crate::repositories::archive::sync::anchor(data, author_id, 1000, 2000)?;
    crate::repositories::archive::sync::finish(data, author_id, Some(5000), None)?;

    // Pause author: ordinary collect is rejected, manual resync succeeds without modifying switch/checkpoint.
    account::set_collection_enabled(data, author_id, false)?;
    assert_eq!(
        block_on(collect(data, None, URL))
            .err()
            .unwrap()
            .to_string(),
        "该作者已暂停采集"
    );
    let r2 = block_on(article_service().resync_article(data, None, ID, |_| true))?;
    assert_eq!(r2.versions.len(), 2);
    let follows = account::list(data)?;
    assert!(!follows[0].enabled);
    let checkpoint: i64 = db::open(data)?.query_row(
        "SELECT through_ms FROM account_sync WHERE account_id=?1",
        [author_id],
        |r| r.get(0),
    )?;
    assert_eq!(checkpoint, 5000);

    // Unfollow author: manual resync still succeeds, without re-following or touching checkpoint.
    account::unfollow(data, author_id)?;
    let r3 = block_on(article_service().resync_article(data, None, ID, |_| true))?;
    server.join().unwrap();
    assert_eq!(r3.versions.len(), 3);
    assert!(account::list(data)?.is_empty());
    let checkpoint_after: i64 = db::open(data)?.query_row(
        "SELECT through_ms FROM account_sync WHERE account_id=?1",
        [author_id],
        |r| r.get(0),
    )?;
    assert_eq!(checkpoint_after, 5000);
    Ok(())
}

#[test]
fn external_readonly_archive_is_preserved_and_reimport_does_not_regress() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path().join("app_data");
    let external = tmp.path().join("external/X");
    let ext_dir = external.join("示例名/旧外部归档");
    fs::create_dir_all(ext_dir.join("图片"))?;
    fs::write(ext_dir.join("封面.png"), PNG_A)?;
    fs::write(ext_dir.join("图片/001.jpg"), JPG_A)?;
    let ext_raw = json!({
        "kind": "article",
        "url": URL,
        "title": "外部只读标题",
        "body": "外部正文",
        "published": "2026-11-11T05:17:19Z",
        "collected": "2026-12-18T01:00:00Z",
        "complete": true,
        "cover": "封面.png",
        "metrics": {"原始互动": "10 likes, 100 views"},
        "blocks": [
            {"type": "text", "text": "外部正文"},
            {"type": "image", "file": "图片/001.jpg"}
        ]
    })
    .to_string();
    fs::write(ext_dir.join("原始数据.json"), &ext_raw)?;

    assert_eq!(
        article_service()
            .run(&data, &external, |_| {})?
            .counts
            .added,
        1
    );
    let v1 = article_service().versions(&data, ID)?;
    assert_eq!(v1.len(), 1);
    assert!(!v1[0].managed);
    let v1_id = v1[0].version_id;

    let listener = mock_browser(&data)?;
    let server = std::thread::spawn(move || serve_tab(&listener, URL, page_v2_changed(false)));
    let resynced = block_on(article_service().resync_article(&data, None, ID, |_| true))?;
    server.join().unwrap();

    // External archive is untouched; v2 is managed; both versions load their own covers/images.
    assert_eq!(fs::read_to_string(ext_dir.join("原始数据.json"))?, ext_raw);
    assert_eq!(fs::read(ext_dir.join("封面.png"))?, PNG_A);
    assert_eq!(resynced.versions.len(), 2);
    assert!(resynced.versions[0].is_latest && resynced.versions[0].managed);
    assert!(!resynced.versions[1].is_latest && !resynced.versions[1].managed);
    assert_eq!(
        article_service()
            .version_cover(&data, ID, v1_id)?
            .as_deref(),
        Some(PNG_A)
    );
    assert_eq!(article_service().version_media(&data, ID, v1_id, 1)?, JPG_A);
    assert_eq!(
        article_service()
            .version_cover(&data, ID, resynced.version_id)?
            .as_deref(),
        Some(GIF_B)
    );

    // Re-importing the older external archive must skip and never regress latest back to v1.
    let report = article_service().run(&data, &external, |_| {})?;
    assert_eq!(report.counts.skipped, 1);
    assert_eq!(article_service().detail(&data, ID)?.title, "第二版标题");
    assert_eq!(article_service().versions(&data, ID)?.len(), 2);
    Ok(())
}

#[test]
fn failures_preserve_local_data_and_do_not_misreport_general_error_as_deleted() -> ImportResult<()>
{
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    run_with_cdp(data, false)?;
    let before = article_service().detail(data, ID)?;
    let before_versions = article_service().versions(data, ID)?;
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || {
        serve_tab(
            &listener,
            URL,
            json!({"error": "原帖已删除，未新增版本，本地文章已保留"}),
        );
        serve_tab(
            &listener,
            URL,
            json!({"error": "需要登录", "blocked": true}),
        );
        serve_tab(
            &listener,
            URL,
            json!({"error": "页面跳转到了其他地址，未读取原帖，请检查链接后重试"}),
        );
        serve_tab(
            &listener,
            URL,
            json!({
                "url": URL,
                "published": "2026-11-11T05:17:19Z",
                "title": "不完整",
                "complete": false,
                "body": "半截",
                "blocks": [{"type": "text", "text": "半截"}],
                "metrics": {},
                "links": []
            }),
        );
    });

    let err_deleted = block_on(article_service().resync_article(data, None, ID, |_| true))
        .err()
        .unwrap()
        .to_string();
    assert!(err_deleted.contains("已删除"));

    let err_blocked = block_on(article_service().resync_article(data, None, ID, |_| true))
        .err()
        .unwrap()
        .to_string();
    assert!(err_blocked.contains("需要登录") && !err_blocked.contains("已删除"));

    let err_redirect = block_on(article_service().resync_article(data, None, ID, |_| true))
        .err()
        .unwrap()
        .to_string();
    assert!(err_redirect.contains("跳转") && !err_redirect.contains("已删除"));

    let err_incomplete = block_on(article_service().resync_article(data, None, ID, |_| true))
        .err()
        .unwrap()
        .to_string();
    assert!(!err_incomplete.contains("已删除"));
    server.join().unwrap();

    // Non-existent article & tampered source_url rejected without hitting browser.
    assert_eq!(
        block_on(article_service().resync_article(data, None, "999999", |_| true))
            .err()
            .unwrap()
            .to_string(),
        "文章不存在"
    );
    assert!(article_service().detail(data, ID)? == before);
    assert_eq!(article_service().versions(data, ID)?, before_versions);
    assert_eq!(count_dirs(&data.join("采集数据/X/示例名")), 1);

    db::open(data)?.execute(
        "UPDATE articles SET source_url='https://x.com/other/status/12345' WHERE article_id=?1",
        [ID],
    )?;
    assert_eq!(
        block_on(article_service().resync_article(data, None, ID, |_| true))
            .err()
            .unwrap()
            .to_string(),
        "原帖链接与本地文章或作者不一致，已保留现有版本，请检查原帖"
    );
    Ok(())
}

#[test]
fn db_commit_failure_cleans_new_archive_and_success_updates_batch_media() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    account::follow(data, "https://x.com/example", "示例", "")?;
    let listener = mock_browser(data)?;
    let url = "https://x.com/example/status/101";
    let server = std::thread::spawn(move || {
        let now = chrono::Utc::now();
        let publication =
            (now - chrono::Duration::days(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        serve_tab(
            &listener,
            "https://x.com/example/articles",
            super::column_page(&[("101", &publication)]),
        );
        serve_tab(
            &listener,
            url,
            json!({
                "url": url,
                "title": "缺图首版",
                "published": publication,
                "body": "正文",
                "complete": true,
                "blocks": [
                    {"type": "text", "text": "正文"},
                    {"type": "image", "url": "https://pbs.twimg.com/media/NEW1?format=jpg&name=small"}
                ],
                "metrics": {},
                "links": [],
                "download": {"reason": "超时"}
            }),
        );
        let full_v2 = json!({
            "url": url,
            "title": "完整新版",
            "published": publication,
            "body": "新版正文",
            "complete": true,
            "blocks": [
                {"type": "text", "text": "新版正文"},
                {"type": "image", "url": "https://pbs.twimg.com/media/NEW2?format=jpg&name=small"}
            ],
            "metrics": {},
            "links": [],
            "download": {"data": STANDARD.encode(JPG_B)}
        });
        serve_tab(&listener, url, full_v2.clone());
        serve_tab(&listener, url, full_v2);
    });

    let batch = Batch::default();
    block_on(batch.execute(data, None, Trigger::Manual))?;
    assert_eq!(
        article_service().history_list(data)?.records[0]
            .media
            .remaining,
        1
    );
    assert_eq!(count_dirs(&data.join("采集数据/X/示例")), 1);

    // Inject DB commit failure: newly staged/renamed archive directory must be rolled back & removed.
    db::open(data)?.execute_batch(
        "CREATE TRIGGER reject_version BEFORE INSERT ON article_versions
         BEGIN SELECT RAISE(ABORT, '入库写入失败'); END;",
    )?;
    let failed = block_on(article_service().resync_article(data, None, "101", |_| true))
        .err()
        .unwrap()
        .to_string();
    assert!(failed.contains("入库写入失败"));
    assert_eq!(article_service().versions(data, "101")?.len(), 1);
    assert_eq!(count_dirs(&data.join("采集数据/X/示例")), 1);
    assert_eq!(
        article_service().history_list(data)?.records[0]
            .media
            .remaining,
        1
    );

    // Remove trigger and succeed: v2 saved, batch_media remaining updated to 0.
    db::open(data)?.execute_batch("DROP TRIGGER reject_version;")?;
    let ok = block_on(article_service().resync_article(data, None, "101", |_| true))?;
    server.join().unwrap();
    assert_eq!(ok.versions.len(), 2);
    assert!(ok.missing.is_empty());
    assert_eq!(count_dirs(&data.join("采集数据/X/示例")), 2);
    assert_eq!(
        article_service().history_list(data)?.records[0]
            .media
            .remaining,
        0
    );
    Ok(())
}
