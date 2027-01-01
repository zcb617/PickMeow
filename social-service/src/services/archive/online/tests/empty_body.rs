use super::*;
use crate::models::batch::{Outcome, Trigger};
use tauri::async_runtime::block_on;

const EMPTY_ID: &str = "2120385360677204999";
const EMPTY_URL: &str = "https://x.com/example_user/status/2120385360677204999";

fn empty_article_response(post_id: &str) -> serde_json::Value {
    json!({
        "data": {
            "tweetResult": {
                "result": {
                    "rest_id": post_id,
                    "article": {
                        "article_results": {
                            "result": {
                                "title": "仅有标题与封面的长文",
                                "content_state": {
                                    "blocks": [],
                                    "entityMap": []
                                }
                            }
                        }
                    }
                }
            }
        }
    })
}

fn empty_article_row(post_id: &str, url: &str, published: &str, title: &str) -> serde_json::Value {
    json!({
        "url": url,
        "published": published,
        "title": title,
        "complete": true,
        "body": "",
        "cover": "https://pbs.twimg.com/media/NEW_COVER?format=jpg&name=small",
        "metrics": {"原始互动": "3 replies, 5 reposts, 12 likes, 8 bookmarks, 456 views"},
        "blocks": [],
        "links": [],
        "article_response_url": format!(
            "https://x.com/i/api/graphql/key/TweetResultByRestId?variables=%7B%22tweetId%22%3A%22{post_id}%22%7D"
        ),
        "article_response": empty_article_response(post_id),
        "download": {"data": "/9j/2Q=="},
    })
}

#[test]
fn empty_body_article_archives_normally_in_single_and_batch_runs() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    follow_author(data)?;
    let listener = mock_browser(data)?;
    let now = chrono::Utc::now();
    let empty_pub =
        (now - chrono::Duration::minutes(2)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let normal_pub =
        (now - chrono::Duration::minutes(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let empty_row = empty_article_row(EMPTY_ID, EMPTY_URL, &empty_pub, "空正文长文");
    let empty_pub_for_server = empty_pub.clone();
    let normal_pub_for_server = normal_pub.clone();
    let server = std::thread::spawn(move || {
        let page = super::column_page(&[
            (EMPTY_ID, &empty_pub_for_server),
            (ID, &normal_pub_for_server),
        ]);
        serve_tab(&listener, "https://x.com/example_user/articles", page);
        serve_tab(&listener, EMPTY_URL, empty_row);
        serve_tab(
            &listener,
            URL,
            json!({
                "url": URL,
                "published": normal_pub_for_server,
                "title": "正常长文",
                "complete": true,
                "body": "正文段落",
                "metrics": {},
                "blocks": [{"type": "text", "text": "正文段落"}],
                "links": []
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
    let report = attempts[0].report.as_ref().unwrap();
    assert_eq!((report.found, report.added, report.existing), (2, 2, 0));
    assert_eq!((report.skipped, report.failed), (0, 0));
    assert!(report.incomplete.is_none());
    let through: i64 =
        db::open(data)?.query_row("SELECT through_ms FROM account_sync", [], |r| r.get(0))?;
    assert_eq!(through, report.to);
    assert!(!data.join("采集失败截图").exists());

    let detail = article_service().detail(data, EMPTY_ID)?;
    assert_eq!(detail.title, "空正文长文");
    assert_eq!(detail.state, "full");
    assert!(detail.body.is_empty());
    assert!(detail.blocks.is_empty());
    assert!(article_service()
        .cover(data, EMPTY_ID)?
        .is_some_and(|bytes| !bytes.is_empty()));
    assert_eq!(article_service().search(data, "空正文长文")?.len(), 1);
    let dir = Path::new(&detail.root).join(&detail.relative);
    assert!(dir.join("原始数据.json").is_file());
    assert!(fs::read_to_string(dir.join("原文.md"))?.starts_with("# 空正文长文\n"));

    // Subsequent single-URL collection recognizes it as already archived without opening the browser.
    assert!(block_on(collect(data, None, EMPTY_URL))?.existing);

    // Resyncing an already-empty article when X still confirms empty content succeeds.
    let listener = mock_browser(data)?;
    let updated = empty_article_row(EMPTY_ID, EMPTY_URL, &empty_pub, "空正文长文（新标题）");
    let server = std::thread::spawn(move || serve_tab(&listener, EMPTY_URL, updated));
    let resynced = block_on(article_service().resync_article(data, None, EMPTY_ID, |_| true))?;
    server.join().unwrap();
    assert_eq!(resynced.versions.len(), 2);
    assert_eq!(resynced.article.title, "空正文长文（新标题）");
    assert!(resynced.article.body.is_empty());
    Ok(())
}

#[test]
fn unconfirmed_empty_body_is_still_rejected() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    follow_author(data)?;
    let listener = mock_browser(data)?;
    let mut row = empty_article_row(EMPTY_ID, EMPTY_URL, "2026-11-11T05:17:19Z", "未确认空正文");
    row["article_response"] = json!({
        "data": {
            "tweetResult": {
                "result": {
                    "rest_id": EMPTY_ID,
                    "article": { "article_results": { "result": {} } }
                }
            }
        }
    });
    let server = std::thread::spawn(move || serve_tab(&listener, EMPTY_URL, row));
    let error = block_on(collect(data, None, EMPTY_URL)).err().unwrap();
    server.join().unwrap();
    assert!(error.to_string().contains("正文不完整"));
    assert!(article_service().list(data)?.is_empty());
    Ok(())
}

#[test]
fn resync_rejects_empty_body_when_existing_article_has_content() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    run_with_cdp(data, false)?;
    let original = article_service().detail(data, ID)?;
    let path = Path::new(&original.root)
        .join(&original.relative)
        .join("原始数据.json");
    let before = fs::read(&path)?;

    let listener = mock_browser(data)?;
    let empty_row = empty_article_row(ID, URL, "2026-11-11T05:17:19Z", "合成 / 标题");
    let server = std::thread::spawn(move || serve_tab(&listener, URL, empty_row));
    let error = block_on(article_service().resync_article(data, None, ID, |_| true))
        .err()
        .unwrap();
    server.join().unwrap();

    assert!(error.to_string().contains("已保留原有版本"));
    assert_eq!(article_service().versions(data, ID)?.len(), 1);
    let current = article_service().detail(data, ID)?;
    assert_eq!(current.body, original.body);
    assert_eq!(current.relative, original.relative);
    assert_eq!(fs::read(&path)?, before);
    Ok(())
}
