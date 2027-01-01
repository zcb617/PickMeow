use super::{article_service, ArticleService};
use super::{db, metrics, mock_browser, serve_tab, Batch, ImportResult};
use crate::{
    models::batch::{Control, Event, Outcome},
    services::account,
};
use serde_json::json;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tauri::async_runtime::block_on;

#[test]
fn scheduled_first_capture_failure_pause_and_manual_update() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let author = account::follow(data, "https://x.com/example", "", "")?;
    let now = chrono::Utc::now();
    let slot = now.timestamp_millis() - 480_000;
    let db = db::open(data)?;
    for (id, hours) in [(101, 10), (102, 60), (103, 100)] {
        db.execute("INSERT INTO articles(article_id,source_url,author_handle,author_name,title,body,content_state,archive_root,relative_dir,published_ms)
            VALUES(?1,?2,'@example','示例','已有文章','正文','full','根目录',?1,?3)",rusqlite::params![id.to_string(),format!("https://x.com/example/status/{id}"),now.timestamp_millis()-hours*3_600_000_i64])?;
    }
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || {
        let publication =
            (now - chrono::Duration::hours(2)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        serve_tab(
            &listener,
            "https://x.com/example/articles",
            super::column_page(&[("100", &publication)]),
        );
        let url = "https://x.com/example/status/100";
        serve_tab(
            &listener,
            url,
            json!({"url":url,"title":"新文章","published":publication,"body":"正文","complete":true,"blocks":[{"type":"text","text":"正文"}],"metrics":{"点赞":7},"links":[]}),
        );
        serve_tab(
            &listener,
            "https://x.com/example/status/101",
            json!({"error":"文章不可用"}),
        );
        let url = "https://x.com/example/status/102";
        serve_tab(&listener, url, json!({"error":"登录失效","blocked":true}));
        serve_tab(
            &listener,
            url,
            json!({"url":url,"metrics":{"浏览":"1.2K","点赞":0}}),
        );
        let url = "https://x.com/example/status/103";
        serve_tab(&listener, url, json!({"url":url,"metrics":{"回复":4}}));
    });
    let batch = Arc::new(Batch::default());
    let weak = Arc::downgrade(&batch);
    let paused = Arc::new(AtomicBool::new(false));
    let seen = paused.clone();
    batch.watch(move |event| {
        if let Event::Paused { reason } = event {
            assert_eq!(reason, "登录失效");
            assert!(!seen.swap(true, Ordering::SeqCst));
            article_service().control(&weak.upgrade().unwrap(), Control::Continue);
        }
    });
    block_on(article_service().scheduled(
        &batch,
        data,
        None,
        super::scheduled_articles(data, slot)?,
    ))?;
    assert!(paused.load(Ordering::SeqCst));
    let records = article_service().history_list(data)?.records;
    let record = &records[0];
    assert_eq!(record.round.outcomes["example"], Outcome::Complete);
    assert!(record.unresolved.is_empty());
    let review = record.review.as_ref().unwrap();
    assert_eq!(
        (review.planned, review.success, review.failures.len()),
        (2, 1, 1)
    );
    assert_eq!(review.failures[0].id, "101");
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM metric_snapshots WHERE slot_ms=? AND run_id=?",
            [slot, record.id],
            |r| r.get::<_, i64>(0)
        )?,
        2
    );
    assert_eq!(article_service().history(data, "100")?.rows.len(), 1);
    assert!(article_service().history(data, "101")?.rows.is_empty());
    let next = metrics::queue(data, &record.round.handles, record.round.started, slot)?;
    assert_eq!(
        next.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
        ["101"]
    );
    // The second day is measured from the scheduled slot, not the later page read.
    for (delta, due) in [(86_399_999, false), (86_400_000, true)] {
        let next = metrics::queue(
            data,
            &record.round.handles,
            record.round.started + delta,
            slot + delta,
        )?;
        assert_eq!(next.iter().any(|a| a.id == "102"), due);
    }
    account::set_collection_enabled(data, author, false)?;
    let settings = crate::services::browser::load(data)?;
    let err = block_on(metrics::observe(
        &mut Default::default(),
        data,
        None,
        &settings,
        &next[0],
    ))
    .err()
    .unwrap();
    assert_eq!(err.to_string(), "该作者已暂停采集");
    let old = block_on(article_service().sync_one(data, None, "103", |_| true))?;
    assert_eq!(old.rows[0].values[3].as_deref(), Some("4"));
    assert_eq!(
        db.query_row("SELECT count(*) FROM x_reply_scans", [], |r| r
            .get::<_, i64>(0))?,
        0
    );
    server.join().unwrap();
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM metric_snapshots WHERE slot_ms IS NULL AND origin='manual'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        1
    );
    db.execute(
        "UPDATE articles SET source_url='https://x.com/example/status/104' WHERE article_id='103'",
        [],
    )?;
    assert!(block_on(article_service().sync_one(data, None, "103", |_| true)).is_err());
    let ops = article_service().history_list(data)?.operations;
    assert_eq!(ops.len(), 2);
    assert!(ops
        .iter()
        .all(|op| op.kind == "metrics" && op.article.as_deref() == Some("103")));
    assert!(ops.iter().any(|op| op.outcome == "success"));
    assert!(ops
        .iter()
        .any(|op| op.outcome == "failed" && op.message.is_some()));
    assert_eq!(article_service().history(data, "103")?.rows.len(), 1);
    Ok(())
}

#[test]
fn review_log_failure_rolls_back_observation() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    super::run_with_cdp(data, false)?;
    let before = article_service().history(data, super::ID)?;
    db::open(data)?.execute_batch("CREATE TRIGGER reject_review BEFORE INSERT ON metric_reviews BEGIN SELECT RAISE(ABORT, '写入失败'); END;")?;
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || {
        serve_tab(
            &listener,
            super::URL,
            json!({"url":super::URL,"metrics":{"点赞":1}}),
        )
    });
    let result = block_on(article_service().sync_one(data, None, super::ID, |_| true));
    server.join().unwrap();
    assert!(result.err().unwrap().to_string().contains("写入失败"));
    let after = article_service().history(data, super::ID)?;
    assert_eq!(before.rows.len(), after.rows.len());
    assert_eq!(before.latest, after.latest);
    Ok(())
}
