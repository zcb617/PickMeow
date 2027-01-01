use super::*;
use crate::models::{
    archive::AuthorItemKind,
    batch::{Outcome, Trigger},
};
use tauri::async_runtime::block_on;

#[test]
fn article_failure_does_not_block_next_post_or_advance_sync() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    follow_author(data)?;
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || {
        let published = (chrono::Utc::now() - chrono::Duration::minutes(1))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        for retry in [false, true] {
            serve_tab(
                &listener,
                "https://x.com/example_user/articles",
                column_page(&[("456", &published), (ID, &published)]),
            );
            serve_tab(
                &listener,
                "https://x.com/example_user/status/456",
                json!({"error":"原帖已删除"}),
            );
            if !retry {
                serve_tab(
                    &listener,
                    URL,
                    json!({"url":URL,"published":published,"title":"正常文章","complete":true,
                    "body":"正文","metrics":{},"blocks":[{"type":"text","text":"正文"}],"links":[]}),
                );
            }
        }
    });
    block_on(Batch::default().run(data, None, Trigger::Manual, |_| true))?;
    server.join().unwrap();
    let tasks = article_service().history_list(data)?;
    let attempts = article_service().details(data, tasks.records[0].id)?;
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0].outcome, Outcome::Retry);
    assert_eq!(attempts[1].outcome, Outcome::Failed);
    for a in &attempts {
        assert_eq!(a.images, 1);
        assert_eq!(a.image_labels, ["帖子 456 采集失败现场"]);
        let r = a.report.as_ref().unwrap();
        assert_eq!(
            (r.found, r.added, r.existing, r.skipped, r.failed),
            (2, usize::from(!a.retry), usize::from(a.retry), 0, 1)
        );
        assert_eq!(r.items.len(), 1);
        assert_eq!(r.items[0].kind, AuthorItemKind::Failed);
        assert_eq!(r.items[0].id, "456");
        assert_eq!(r.items[0].reason, "原帖已删除");
        assert!(r.incomplete.as_ref().unwrap().contains("456"));
    }
    assert_eq!(article_service().list(data)?.len(), 1);
    let through: Option<i64> =
        db::open(data)?.query_row("SELECT through_ms FROM account_sync", [], |r| r.get(0))?;
    assert_eq!(through, None);
    Ok(())
}

#[test]
fn manual_roster_uses_the_requested_range_again_on_batch_retry() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    follow_author(data)?;
    let listener = mock_browser(data)?;
    let published = "2026-12-01T10:00:00Z";
    let published_ms = chrono::DateTime::parse_from_rfc3339(published)?.timestamp_millis();
    let server = std::thread::spawn(move || {
        for in_window in [false, true, true] {
            serve_tab(
                &listener,
                "https://x.com/example_user/articles",
                column_page(&[(ID, published)]),
            );
            if in_window {
                serve_tab(&listener, URL, json!({"error":"原帖已删除"}));
            }
        }
    });
    let batch = Batch::default();
    let to = published_ms + 600_000;
    block_on(article_service().execute_manual(
        &batch,
        data,
        None,
        None,
        (published_ms + 1_000)..=to,
    ))?;
    block_on(article_service().execute_manual(&batch, data, None, None, published_ms..=to))?;
    server.join().unwrap();
    let records = article_service().history_list(data)?.records;
    assert_eq!(records.len(), 2);
    for record in &records {
        assert!(!record.round.specified);
        assert_eq!(record.round.handles, ["example_user"]);
    }
    let attempts = article_service().details(data, records[1].id)?;
    assert_eq!(attempts[0].report.as_ref().unwrap().found, 0);
    let attempts = article_service().details(data, records[0].id)?;
    assert_eq!(attempts.len(), 2);
    assert!(attempts[1].retry);
    for attempt in attempts {
        let report = attempt.report.unwrap();
        assert_eq!(
            (report.from, report.to, report.found),
            (published_ms, to, 1)
        );
    }
    assert_eq!(
        db::open(data)?.query_row("SELECT count(*) FROM account_sync", [], |r| r
            .get::<_, u32>(0))?,
        0
    );
    Ok(())
}

#[test]
fn access_restriction_stops_after_individual_failures_and_caps_images() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    follow_author(data)?;
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || {
        let published = (chrono::Utc::now() - chrono::Duration::minutes(1)).to_rfc3339();
        let ids = ["11", "12", "13", "14", "15", "16", "17", "18", "19"];
        serve_tab(
            &listener,
            "https://x.com/example_user/articles",
            column_page(&ids.map(|id| (id, published.as_str()))),
        );
        for id in &ids[..8] {
            let row = if *id == "18" {
                json!({"blocked":true,"error":"需要登录"})
            } else {
                json!({"error":"页面已跳转"})
            };
            serve_tab(
                &listener,
                &format!("https://x.com/example_user/status/{id}"),
                row,
            );
        }
    });
    let mut shots = Shots::default();
    let report = block_on(author::sync_at(
        data,
        None,
        "example_user",
        None,
        None,
        &mut shots,
        |_| true,
    ))?;
    server.join().unwrap();
    assert_eq!((report.found, report.failed, report.items.len()), (9, 7, 7));
    assert!(matches!(
        report.interruption,
        Some(crate::models::archive::Interruption::Pause(_))
    ));
    assert_eq!(report.incomplete.as_deref(), Some("帖子 18：需要登录"));
    assert_eq!((shots.names.len(), shots.labels.len()), (6, 6));
    Ok(())
}

#[test]
fn column_captures_first_bad_entry_before_scroll_and_terminal_error_once() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    follow_author(data)?;
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || {
        for next in [column_page(&[]), json!({"error":"网页加载失败"})] {
            serve_tab(
                &listener,
                "https://x.com/example_user/articles",
                json!({
                    "tweets":[{}], "loading":false,"empty":false,"after_scroll":next
                }),
            );
        }
    });
    block_on(Batch::default().run(data, None, Trigger::Manual, |_| true))?;
    server.join().unwrap();
    let tasks = article_service().history_list(data)?;
    let attempts = article_service().details(data, tasks.records[0].id)?;
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0].image_labels, ["专栏返回异常数据时"]);
    assert_eq!(
        attempts[1].image_labels,
        ["专栏返回异常数据时", "读取作者专栏出错时的页面"]
    );
    for attempt in attempts {
        assert_eq!(attempt.images, attempt.image_labels.len());
    }
    Ok(())
}
