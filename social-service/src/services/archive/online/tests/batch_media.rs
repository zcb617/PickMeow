use super::{article_service, ArticleService};
use super::{db, mock_browser, serve_tab, Batch, ImportResult};
use crate::{
    models::batch::{Outcome, Trigger},
    services::account,
};
use serde_json::json;
use tauri::async_runtime::block_on;

const EMPTY: &str = "data:text/html,<title>Media</title>";

#[test]
fn repair_four_media_in_two_articles_then_finish_one_gap_after_restart() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    account::follow(data, "https://x.com/example", "", "")?;
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || {
        let now = chrono::Utc::now();
        let publication = |days| {
            (now - chrono::Duration::days(days)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        };
        serve_tab(
            &listener,
            "https://x.com/example/articles",
            super::column_page(&[("101", &publication(1)), ("102", &publication(2))]),
        );
        for (id, days, count) in [(101, 1, 3), (102, 2, 1)] {
            let url = format!("https://x.com/example/status/{id}");
            let mut blocks = vec![json!({"type":"text","text":"正文"})];
            for n in 1..=count {
                blocks.push(json!({"type":"image","url":format!("https://pbs.twimg.com/media/NEW{n}?format=jpg&name=small")}));
            }
            serve_tab(
                &listener,
                &url,
                json!({"url":url,"title":format!("测试{id}"),"published":publication(days),"body":"正文","complete":true,"blocks":blocks,"metrics":{},"links":[],"download":{"reason":"超时"}}),
            );
        }
        for fail in [true, true, false] {
            serve_tab(
                &listener,
                EMPTY,
                json!({"fail_third":fail,"download":{"data":"/9j/2Q=="}}),
            );
        }
    });
    let batch = Batch::default();
    block_on(batch.execute(data, None, Trigger::Manual))?;
    let before = article_service().history_list(data)?;
    let run = &before.records[0];
    let id = run.id;
    assert_eq!(run.round.outcomes["example"], Outcome::Complete);
    let check_counts = |articles, items| -> ImportResult<()> {
        let media = &article_service().history_list(data)?.records[0].media;
        assert_eq!((media.articles, media.remaining), (articles, items));
        let details = article_service().details(data, id)?;
        let report = details[0].report.as_ref().unwrap();
        assert_eq!(report.items.len(), 2);
        assert!(report
            .items
            .iter()
            .all(|item| item.kind == crate::models::archive::AuthorItemKind::MissingMedia));
        assert_eq!(report.items[0].title.as_deref(), Some("测试101"));
        assert_eq!(
            (report.partial, report.missing_items),
            (articles as usize, Some(items as usize))
        );
        Ok(())
    };
    check_counts(2, 4)?;
    let mut events = vec![];
    let result = block_on(article_service().repair_batch_media(
        data,
        None,
        id,
        |e| events.push(e),
        |_| true,
    ))?;
    assert_eq!((result.planned, result.saved), (4, 3));
    assert_eq!(events.last().unwrap().index, 2);
    assert_eq!(events.last().unwrap().saved, 2);
    article_service().recover(data)?;
    let after = article_service().history_list(data)?;
    let record = &after.records[0];
    assert_eq!(record.round.outcomes["example"], Outcome::Complete);
    assert_eq!(
        (
            record.media.planned,
            record.media.saved,
            record.media.remaining
        ),
        (Some(4), 3, 1)
    );
    check_counts(1, 1)?;
    assert_eq!(
        article_service()
            .list(data)?
            .iter()
            .filter(|row| row.missing > 0)
            .count(),
        1
    );
    let result = block_on(article_service().repair_batch_media(data, None, id, |_| {}, |_| true))?;
    assert_eq!((result.planned, result.saved), (1, 1));
    let ops = article_service().history_list(data)?.operations;
    assert_eq!(ops.len(), 2);
    assert!(ops.iter().all(|op| op.kind == "media"));
    assert!(ops
        .iter()
        .any(|op| op.outcome == "partial" && op.message.is_some()));
    assert!(ops.iter().any(|op| op.outcome == "success"));
    server.join().unwrap();
    check_counts(0, 0)?;
    assert_eq!(
        block_on(article_service().repair_batch_media(
            data,
            None,
            id,
            |_| panic!("no media left"),
            |_| true
        ))?
        .planned,
        0
    );
    assert_eq!(
        db::open(data)?.query_row("SELECT count(*) FROM metric_snapshots", [], |r| r
            .get::<_, i64>(0))?,
        2
    );
    Ok(())
}

#[test]
fn upgrade_v4_links_only_matching_articles_and_single_repair_updates_history() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    super::run_with_cdp(data, false)?;
    let db = db::open(data)?;
    let at: i64 = db.query_row("SELECT collected_ms FROM metric_snapshots", [], |r| {
        r.get(0)
    })?;
    // Remove post-V4 schema changes, retaining the synthetic article and snapshot.
    db.execute_batch(
        "DROP TABLE x_replies; DROP TABLE x_reply_scans;
        DROP TABLE youtube_channel_profiles;
        DROP TABLE youtube_attempts;
        DROP TABLE youtube_tasks;
        DROP TABLE youtube_metrics;
        DROP TABLE youtube_videos;
        DROP TABLE youtube_channel_sync;
        ALTER TABLE followed_accounts DROP COLUMN youtube_enabled_ms;
        DROP TABLE short_post_metrics;
        DROP TABLE short_post_sources;
        DROP TABLE short_post_task_authors;
        DROP TABLE short_posts;
        DROP TABLE short_post_tasks;
        ALTER TABLE blocks DROP COLUMN format_json;
        UPDATE articles SET current_version_id=NULL;
        ALTER TABLE articles DROP COLUMN current_version_id;
        DROP TABLE api_service_config;
        DROP TABLE article_version_blocks; DROP TABLE article_versions;
        DROP TABLE manual_tasks; DROP TABLE metric_reviews; DROP INDEX observed_slot;
        ALTER TABLE metric_snapshots DROP COLUMN slot_ms;
        ALTER TABLE metric_snapshots DROP COLUMN run_id;
        ALTER TABLE metric_snapshots DROP COLUMN origin;",
    )?;
    db.execute_batch("DROP TABLE batch_media; DROP TABLE batch_attempts; DROP TABLE batch_runs; DROP TABLE prior_sync_errors;")?;
    db.execute_batch(include_str!(
        "../../../../../../social-dao/src/migrations/004_batch_history.sql"
    ))?;
    let snapshot = json!({"started":at-100,"handles":["example_user"],"trigger":"retry","browser":"docker","added":1,"outcomes":{"example_user":"complete"}});
    let mut attempt = json!({"sequence":1,"handle":"example_user","at":at+100,"retry":false,"outcome":"complete","images":0,"report":{"from":0,"to":at-100,"found":1,"added":1,"existing":0,"partial":1,"first":super::ID}});
    for id in 1..=2 {
        if id == 2 {
            attempt["report"]["first"] = json!("different");
        }
        db.execute(
            "INSERT INTO batch_runs VALUES(?1,?2,'finished',?3)",
            rusqlite::params![id, snapshot.to_string(), at + 110],
        )?;
        db.execute(
            "INSERT INTO batch_attempts VALUES(?1,1,?2,'[]')",
            rusqlite::params![id, attempt.to_string()],
        )?;
    }
    drop(db);
    article_service().recover(data)?;
    article_service().recover(data)?;
    let before = article_service().history_list(data)?;
    assert!(before.records[0].media.unverified);
    assert_eq!(
        article_service().details(data, 2)?[0]
            .report
            .as_ref()
            .unwrap()
            .missing_items,
        None
    );
    assert_eq!(before.records[0].media.remaining, 0);
    assert_eq!(before.records[1].media.remaining, 1);
    let listener = mock_browser(data)?;
    let server =
        std::thread::spawn(move || serve_tab(&listener, super::URL, super::repair_media::page()));
    block_on(article_service().repair_media(data, None, super::ID, |_| {}, |_| true))?;
    server.join().unwrap();
    assert_eq!(
        article_service().details(data, 1)?[0]
            .report
            .as_ref()
            .unwrap()
            .partial,
        0
    );
    assert_eq!(
        article_service().history_list(data)?.records[1]
            .media
            .remaining,
        0
    );
    assert_eq!(
        article_service().details(data, 2)?[0]
            .report
            .as_ref()
            .unwrap()
            .partial,
        1
    );
    Ok(())
}
