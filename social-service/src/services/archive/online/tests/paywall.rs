use super::*;
use crate::models::batch::{Outcome, Trigger};
use tauri::async_runtime::block_on;

#[test]
fn batch_skips_locked_article_collects_next_and_advances() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    follow_author(data)?;
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || {
        let now = chrono::Utc::now();
        let published =
            (now - chrono::Duration::minutes(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let twitter_time =
            |dt: chrono::DateTime<chrono::Utc>| dt.format("%a %b %d %T %z %Y").to_string();
        let older = twitter_time(now - chrono::Duration::days(120));
        let locked = twitter_time(now - chrono::Duration::minutes(1));
        let mut page = super::column_page(&[(ID, &published)]);
        let tweets = page["tweets"].as_array_mut().unwrap();
        tweets.insert(
            0,
            json!({
                "__typename": "TweetPreviewDisplay",
                "cta": {"title": "Subscribe to unlock"},
                "tweet": {
                    "rest_id": "456",
                    "created_at": locked,
                    "article_preview": {"article_id": 1456, "title": "付费长文", "preview_text": "预览"}
                }
            }),
        );
        tweets.push(json!({
            "__typename": "TweetPreviewDisplay",
            "cta": {"title": "Subscribe to unlock"},
            "tweet": {
                "rest_id": "789",
                "created_at": older,
                "article_preview": {"article_id": 1789, "title": "历史付费长文", "preview_text": "预览"}
            }
        }));
        serve_tab(&listener, "https://x.com/example_user/articles", page);
        serve_tab(
            &listener,
            "https://x.com/example_user/status/456",
            json!({"paywall":true}),
        );
        serve_tab(
            &listener,
            URL,
            json!({
                "url":URL,"published":published,"title":"公开文章","complete":true,
                "body":"正文","metrics":{},"blocks":[{"type":"text","text":"正文"}],"links":[]
            }),
        );
    });
    let batch = Batch::default();
    block_on(batch.run(data, None, Trigger::Manual, |_| true))?;
    server.join().unwrap();
    let tasks = article_service().history_list(data)?;
    let attempts = article_service().details(data, tasks.records[0].id)?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].outcome, Outcome::Complete);
    assert_eq!(attempts[0].images, 0);
    let report = attempts[0].report.as_ref().unwrap();
    assert_eq!((report.found, report.added, report.existing), (2, 1, 0));
    assert_eq!(
        (report.skipped, report.failed, report.items.len()),
        (1, 0, 1)
    );
    assert_eq!(
        report.items[0].kind,
        crate::models::archive::AuthorItemKind::Paywall
    );
    assert_eq!(report.items[0].url, "https://x.com/example_user/status/456");
    assert_eq!(report.first.as_deref(), Some(ID));
    assert!(report.incomplete.is_none());
    let through: i64 =
        db::open(data)?.query_row("SELECT through_ms FROM account_sync", [], |r| r.get(0))?;
    assert_eq!(through, report.to);
    assert_eq!(article_service().list(data)?.len(), 1);
    Ok(())
}

#[test]
fn manual_paywall_explains_skip_without_publishing_or_replacing_history() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    run_with_cdp(data, false)?;
    let original = article_service().detail(data, ID)?;
    let path = Path::new(&original.root)
        .join(&original.relative)
        .join("原始数据.json");
    let before = fs::read(&path)?;
    let listener = mock_browser(data)?;
    let other = "https://x.com/example_user/status/456";
    let server = std::thread::spawn(move || {
        for url in [other, URL] {
            serve_tab(&listener, url, json!({"paywall":true}));
        }
    });
    let single = block_on(collect(data, None, other)).err().unwrap();
    let resync = block_on(article_service().resync_article(data, None, ID, |_| true))
        .err()
        .unwrap();
    server.join().unwrap();
    for error in [single, resync] {
        assert!(error.is::<x::article::Paywall>());
        assert!(error.to_string().contains("付费订阅专属"));
    }
    assert!(!data.join("采集失败截图").exists());
    assert_eq!(article_service().list(data)?.len(), 1);
    assert_eq!(article_service().versions(data, ID)?.len(), 1);
    assert_eq!(
        article_service().detail(data, ID)?.relative,
        original.relative
    );
    assert_eq!(fs::read(path)?, before);
    Ok(())
}
