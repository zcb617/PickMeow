use super::{article_service, ArticleService};
use super::{mock_browser, serve_tab, Batch};
use crate::services::short_post::{short_post_service, ShortPostService};
use crate::{
    db,
    models::{
        batch::{Control, Event, Outcome, RunState, Trigger},
        schedule::CollectionKind::{Articles, Post},
        ImportResult,
    },
    services::{account, schedule},
};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    fs,
};
use tauri::async_runtime::block_on;

fn write_scope(data: &std::path::Path, scope: Value) -> ImportResult<()> {
    let file = data.join("browser.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&file)?)?;
    config["schedule"]["scope"] = scope;
    fs::write(file, serde_json::to_vec(&config)?)?;
    Ok(())
}

#[test]
fn manual_articles_and_retry_ignore_the_saved_schedule_scope() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    account::follow(data, "https://x.com/one", "", "")?;
    let listener = mock_browser(data)?;
    write_scope(data, json!(["post"]))?;
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            serve_tab(
                &listener,
                "https://x.com/one/articles",
                json!({"error":"未核实专栏"}),
            );
        }
        serve_tab(
            &listener,
            "https://x.com/one/articles",
            json!({"rows":[],"unverified":0,"empty":true,"loading":false,"y":0}),
        );
    });
    let batch = Batch::default();
    block_on(article_service().execute_from(&batch, data, None, Trigger::Manual, None))?;
    let history = || article_service().history_list(data);
    let original = history()?.records.pop().unwrap();
    assert_eq!(original.round.handles, ["one"]);
    assert_eq!(original.unresolved, ["one"]);
    write_scope(data, json!([]))?;
    block_on(article_service().execute_from(
        &batch,
        data,
        None,
        Trigger::Retry,
        Some(original.id),
    ))?;
    server.join().unwrap();
    let retried = &history()?.records[0];
    assert_eq!(retried.round.source, Some(original.id));
    assert_eq!(retried.round.outcomes["one"], Outcome::Complete);
    assert!(short_post_service().history(data, false)?.is_empty());
    Ok(())
}

#[test]
fn rejected_article_start_is_recorded_without_opening_a_browser() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    account::follow(data, "https://x.com/one", "", "")?;
    let listener = mock_browser(data)?;
    listener.set_nonblocking(true)?;
    let batch = Batch::default();
    let aborted = Cell::new(false);
    let failed = block_on(batch.run(data, None, Trigger::Manual, |event| match event {
        Event::Start { handles, .. } => {
            assert_eq!(handles, ["one"]);
            false
        }
        Event::Aborted { message } => {
            assert_eq!(message, "无法发送采集进度，未启动任务");
            aborted.set(true);
            true
        }
        _ => panic!("rejected start must abort"),
    }));
    assert!(failed.is_err());
    assert!(aborted.get());
    assert_eq!(
        article_service().history_list(data)?.records[0].state,
        RunState::Interrupted
    );
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    Ok(())
}

#[test]
fn empty_and_disabled_rosters_never_open_a_browser() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let id = account::follow(data, "https://x.com/only", "", "")?;
    account::unfollow(data, id)?;
    account::follow(data, "https://www.youtube.com/@only", "", "")?;
    std::fs::write(data.join("browser.json"), "{")?;
    let batch = Batch::default();
    for retry in [false, true] {
        let trigger = if retry {
            Trigger::Retry
        } else {
            Trigger::Scheduled
        };
        let error = block_on(batch.run(data, None, trigger, |_| panic!("no eligible X account")))
            .err()
            .unwrap();
        assert_eq!(
            error.to_string(),
            if retry {
                "没有仍启用采集的失败作者"
            } else {
                "请先在关注管理中启用 X 作者采集"
            }
        );
    }
    assert!(!data.join("采集数据").exists());
    Ok(())
}

#[test]
fn batch_rechecks_eligibility_retries_last_and_resumes_in_place() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    account::follow(data, "https://x.com/one", "", "")?;
    account::follow(data, "https://x.com/two", "", "")?;
    let three = account::follow(data, "https://x.com/three", "", "")?;
    let four = account::follow(data, "https://x.com/four", "", "")?;
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || {
        let success = json!({"rows":[],"unverified":0,"empty":true,"loading":false,"y":0});
        let failed = json!({"error":"未核实专栏"});
        let login = json!({"error":"需要登录","blocked":true});
        for (handle, page) in [
            ("one", failed.clone()),
            ("two", login),
            ("two", success.clone()),
            ("one", failed),
            ("one", success),
        ] {
            serve_tab(&listener, &format!("https://x.com/{handle}/articles"), page);
        }
    });
    let batch = Batch::default();
    let log = RefCell::new(Vec::new());
    let start = Cell::new(0);
    let pauses = Cell::new(0);
    let result = block_on(batch.run(data, None, Trigger::Scheduled, |event| {
        match event {
            Event::Start { handles, to, .. } => {
                start.set(to);
                assert_eq!(handles, ["one", "two", "three", "four"]);
                account::set_collection_enabled(data, three, false).unwrap();
                account::unfollow(data, four).unwrap();
                account::follow(data, "https://x.com/next", "", "").unwrap();
            }
            Event::Attempt {
                handle,
                retry,
                outcome,
                ..
            } => log.borrow_mut().push((handle, retry, outcome)),
            Event::Paused { reason } => {
                assert_eq!(reason, "需要登录");
                pauses.set(pauses.get() + 1);
                article_service().control(&batch, Control::Continue);
            }
            _ => (),
        }
        true
    }))?;
    assert_eq!((result.stopped, result.failed, pauses.get()), (false, 1, 1));
    let shots = std::fs::read_dir(data.join("采集失败截图"))?.collect::<Result<Vec<_>, _>>()?;
    assert_eq!(shots.len(), 3);
    assert!(shots
        .iter()
        .all(|s| s.file_name().to_string_lossy().contains("-专栏-")));
    assert_eq!(
        *log.borrow(),
        [
            ("one".into(), false, Outcome::Retry),
            ("two".into(), false, Outcome::Interrupted),
            ("two".into(), false, Outcome::Complete),
            ("three".into(), false, Outcome::Skipped),
            ("four".into(), false, Outcome::Skipped),
            ("one".into(), true, Outcome::Failed),
        ]
    );
    let db = db::open(data)?;
    let counts: (i64, i64, i64, i64) = db.query_row(
        "SELECT count(*),count(through_ms),max(through_ms),count(distinct initial_from_ms)
         FROM account_sync",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    assert_eq!(counts, (2, 1, start.get(), 1));
    // Simulate a new client session: no live feed or in-memory failure list.
    drop(batch);
    article_service().recover(data)?;
    let before = article_service().history_list(data)?;
    assert_eq!(before.pending, ["one"]);
    let original = &before.records[0];
    assert_eq!(original.round.outcomes["one"], Outcome::Failed);
    assert_eq!(original.unresolved, ["one"]);
    let attempts = article_service().details(data, original.id)?;
    assert_eq!(attempts.len(), 6);
    assert_eq!(attempts[0].outcome, Outcome::Retry);
    assert_eq!(attempts[5].outcome, Outcome::Failed);
    assert!(attempts[5].retry);
    assert_eq!(
        article_service().screenshot(data, original.id, 6, 0)?,
        [255, 216, 255, 217]
    );
    assert!(article_service()
        .screenshot(data, original.id, 3, 0)
        .is_err());
    let batch = Batch::default();
    block_on(article_service().execute_from(
        &batch,
        data,
        None,
        Trigger::Retry,
        Some(original.id),
    ))?;
    let after = article_service().history_list(data)?;
    assert!(after.pending.is_empty());
    assert_eq!(after.records.len(), 2);
    assert_eq!(after.records[0].round.handles, ["one"]);
    assert_eq!(after.records[0].round.source, Some(original.id));
    assert_eq!(after.records[1].round.outcomes["one"], Outcome::Failed);
    assert!(after.records[1].unresolved.is_empty());
    assert!(block_on(article_service().execute_from(
        &batch,
        data,
        None,
        Trigger::Retry,
        Some(original.id)
    ))
    .is_err());
    server.join().unwrap();
    assert_eq!(
        db.query_row("SELECT count(through_ms) FROM account_sync", [], |r| r
            .get::<_, i64>(0))?,
        2
    );
    Ok(())
}

#[test]
fn disabling_before_retry_or_detail_skips_without_advancing() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let first = account::follow(data, "https://x.com/one", "", "")?;
    let second = account::follow(data, "https://x.com/two", "", "")?;
    let listener = mock_browser(data)?;
    let server = std::thread::spawn(move || {
        serve_tab(
            &listener,
            "https://x.com/one/articles",
            json!({"error":"读取失败"}),
        );
        let published = chrono::DateTime::<chrono::Utc>::from(
            std::time::SystemTime::now() - std::time::Duration::from_secs(60),
        );
        serve_tab(
            &listener,
            "https://x.com/two/articles",
            super::column_page(&[("123", &published.to_rfc3339())]),
        );
    });
    let batch = Batch::default();
    let log = RefCell::new(Vec::new());
    let result = block_on(batch.run(data, None, Trigger::Manual, |event| {
        match event {
            Event::Attempt {
                handle, outcome, ..
            } => {
                if outcome == Outcome::Retry {
                    account::set_collection_enabled(data, first, false).unwrap();
                }
                log.borrow_mut().push((handle, outcome));
            }
            Event::Working {
                progress: Some(p), ..
            } if p.phase == "collect" => {
                account::set_collection_enabled(data, second, false).unwrap();
            }
            Event::Paused { .. } => panic!("unexpected browser request"),
            _ => (),
        }
        true
    }))?;
    server.join().unwrap();
    assert_eq!(
        *log.borrow(),
        [
            ("one".into(), Outcome::Retry),
            ("two".into(), Outcome::Skipped),
            ("one".into(), Outcome::Skipped)
        ]
    );
    assert_eq!(result.failed, 0);
    assert_eq!(
        db::open(data)?.query_row("SELECT count(through_ms) FROM account_sync", [], |r| r
            .get::<_, i64>(0))?,
        0
    );
    assert!(!data.join("采集数据").exists());
    Ok(())
}

#[test]
fn startup_collection_replays_results_to_late_subscribers() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    account::follow(data, "https://x.com/one", "", "")?;
    let listener = mock_browser(data)?;
    write_scope(data, json!(["post", "Articles", "Articles", "post"]))?;
    let server = std::thread::spawn(move || {
        serve_tab(
            &listener,
            "https://x.com/one/articles",
            json!({"rows":[],"unverified":0,"empty":true,"loading":false,"y":0}),
        );
    });
    let batch = Batch::default();
    block_on(article_service().scheduled(
        &batch,
        data,
        None,
        super::scheduled_articles(data, 123)?,
    ))?;
    server.join().unwrap();
    for _ in 0..2 {
        let (send, events) = std::sync::mpsc::channel();
        batch.watch(move |event| send.send(event).unwrap());
        let replay: Vec<_> = events.try_iter().collect();
        assert!(matches!(replay.as_slice(), [
            Event::Start {trigger:Trigger::Scheduled, ..},
            Event::Attempt {outcome:Outcome::Complete, ..},
            Event::Review { progress },
            Event::Finished {summary},
        ] if progress.planned == 0 && !summary.stopped && summary.failed == 0));
    }
    Ok(())
}

#[test]
fn browser_changes_only_affect_the_next_batch() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    account::follow(data, "https://x.com/one", "", "")?;
    let next_browser = mock_browser(data)?;
    let next_url = format!("http://{}", next_browser.local_addr()?);
    let listener = mock_browser(data)?;
    let mut config = schedule::configuration(data)?;
    config.plan.scope = vec![Articles];
    schedule::save(data, config.settings, config.plan)?;
    let server = std::thread::spawn(move || {
        serve_tab(
            &listener,
            "https://x.com/one/articles",
            json!({"rows":[],"unverified":0,"empty":true,"loading":false,"y":0}),
        );
    });
    let batch = Batch::default();
    block_on(batch.run(data, None, Trigger::Manual, |event| {
        match event {
            Event::Start { handles, .. } => {
                assert_eq!(handles, ["one"]);
                let mut config = schedule::configuration(data).unwrap();
                config.plan.scope = vec![Post];
                config.settings.docker_url = next_url.clone();
                schedule::save(data, config.settings, config.plan).unwrap();
            }
            Event::Paused { reason } => panic!("unexpected pause: {reason}"),
            _ => (),
        }
        true
    }))?;
    let records = article_service().history_list(data)?.records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].round.outcomes["one"], Outcome::Complete);
    server.join().unwrap();
    let server = std::thread::spawn(move || {
        serve_tab(
            &next_browser,
            "https://x.com/one/articles",
            json!({"rows":[],"unverified":0,"empty":true,"loading":false,"y":0}),
        );
    });
    block_on(article_service().execute_from(&batch, data, None, Trigger::Manual, None))?;
    server.join().unwrap();
    let records = article_service().history_list(data)?.records;
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].round.outcomes["one"], Outcome::Complete);
    Ok(())
}

#[test]
fn stopping_while_paused_does_not_start_an_author() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    account::follow(dir.path(), "https://x.com/one", "", "")?;
    let batch = Batch::default();
    let summary = block_on(batch.run(dir.path(), None, Trigger::Manual, |event| {
        match event {
            Event::Start { .. } => article_service().control(&batch, Control::Pause),
            Event::Paused { .. } => article_service().control(&batch, Control::Stop),
            _ => panic!("author must not run"),
        }
        true
    }))?;
    assert!(summary.stopped);
    assert_eq!(summary.failed, 0);
    Ok(())
}

#[tokio::test]
async fn browser_permission_is_held_across_authors_and_reacquired_after_pause() -> ImportResult<()>
{
    use crate::services::browser;
    use std::{
        future::Future,
        pin::pin,
        task::{Context, Poll, Waker},
    };

    let dir = tempfile::tempdir()?;
    let data = dir.path();
    for handle in ["one", "two", "three"] {
        account::follow(data, &format!("https://x.com/{handle}"), "", "")?;
    }
    let listener = mock_browser(data)?;
    let settings = browser::load(data)?;
    let available = || {
        let mut attempt = pin!(browser::acquire(&settings, || true, || false));
        matches!(
            attempt
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop())),
            Poll::Ready(Ok(Some(_)))
        )
    };
    let handles = account::accounts(data)?
        .into_iter()
        .map(|a| a.handle)
        .collect::<Vec<_>>();
    let server = std::thread::spawn(move || {
        for handle in handles {
            serve_tab(
                &listener,
                &format!("https://x.com/{handle}/articles"),
                json!({"rows":[],"unverified":0,"empty":true,"loading":false,"y":0}),
            );
        }
    });
    let batch = Batch::default();
    let completed = Cell::new(0);
    let resumed = Cell::new(false);
    let summary = batch
        .run(data, None, Trigger::Manual, |event| {
            match event {
                Event::Working { .. } => assert!(!available()),
                Event::Attempt {
                    outcome: Outcome::Complete,
                    ..
                } => {
                    // The permission must still be held even though this author's tab is closed.
                    assert!(!available());
                    completed.set(completed.get() + 1);
                    if completed.get() == 2 {
                        article_service().control(&batch, Control::Pause);
                    }
                }
                Event::Paused { .. } => {
                    assert!(
                        available(),
                        "pause must release the browser before publishing"
                    );
                    article_service().control(&batch, Control::Continue);
                }
                Event::BrowserWaiting { waiting: false } => {
                    assert!(
                        !available(),
                        "resume must own the browser before publishing"
                    );
                    resumed.set(true);
                }
                _ => (),
            }
            true
        })
        .await?;
    server.join().unwrap();
    assert_eq!(completed.get(), 3);
    assert!(resumed.get());
    assert!(!summary.stopped && summary.failed == 0);
    assert!(available());
    Ok(())
}

#[tokio::test]
async fn stopping_while_waiting_never_opens_a_tab_or_records_a_failed_attempt() -> ImportResult<()>
{
    use crate::services::browser;

    let dir = tempfile::tempdir()?;
    let data = dir.path();
    account::follow(data, "https://x.com/one", "", "")?;
    let listener = mock_browser(data)?;
    listener.set_nonblocking(true)?;
    let settings = browser::load(data)?;
    let _owner = browser::acquire(&settings, || true, || panic!("free"))
        .await?
        .unwrap();
    let batch = Batch::default();
    let summary = batch
        .run(data, None, Trigger::Manual, |event| {
            match event {
                Event::Start { .. } => (),
                Event::BrowserWaiting { waiting: true } => {
                    article_service().control(&batch, Control::Stop)
                }
                _ => panic!("no browser work may start"),
            }
            true
        })
        .await?;
    assert!(summary.stopped && summary.failed == 0);
    let record = &article_service().history_list(data)?.records[0];
    assert!(article_service().details(data, record.id)?.is_empty());
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    Ok(())
}
