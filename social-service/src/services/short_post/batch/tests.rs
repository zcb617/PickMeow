use super::*;
use crate::{
    db,
    models::short_post::{FetchResult, PostAuthor, PostMedia, PostMetrics, ReplyTarget, ShortPost},
    services::short_post::tests::{fake, Fetch},
};
use std::{
    future::{poll_fn, Future},
    task::Poll,
};

fn follow(data: &Path, handle: &str) -> ImportResult<i64> {
    account::follow(data, &format!("https://x.com/{handle}"), "", "")
}

fn collected(posts: Vec<ShortPost>) -> Fetch {
    Box::pin(async {
        Ok(FetchResult {
            posts,
            warning: None,
        })
    })
}

fn failure() -> Fetch {
    Box::pin(async { Err("获取首页失败".into()) })
}

fn author(handle: &str) -> PostAuthor {
    PostAuthor {
        handle: handle.into(),
        name: handle.into(),
        url: Some(format!("https://x.com/{handle}")),
    }
}

fn post(id: &str) -> ShortPost {
    ShortPost {
        id: id.into(),
        url: format!("https://x.com/Original/status/{id}"),
        text: "正文".into(),
        published_ms: 1_500,
        author: author("Original"),
        media: vec![PostMedia {
            kind: "video".into(),
            url: Some("https://video.twimg.com/example.mp4".into()),
            thumbnail_url: Some("https://pbs.twimg.com/ext_tw_video_thumb/example.jpg".into()),
            width: Some(800),
            height: Some(640),
            duration: Some(1.5),
        }],
        metrics: PostMetrics {
            likes: Some(0),
            quotes: Some(9),
            ..PostMetrics::default()
        },
        replying_to: Some(ReplyTarget {
            handle: Some("Target".into()),
            post_id: Some("42".into()),
            url: None,
        }),
        quote: None,
        reposted_by: None,
    }
}

mod media_archive;

#[tokio::test]
async fn scheduled_posts_do_not_open_threads_or_hold_the_queue() -> ImportResult<()> {
    use crate::services::{archive, browser, interaction::DAY};
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    follow(data, "Original")?;
    let _listener = archive::mock_browser(data)?;
    let mut service = fake(data, |request| {
        if matches!(request.scope, FetchScope::TimeRange { from_ms: 1, .. }) {
            let mut root = post("100");
            root.published_ms = now_ms() - 3 * DAY;
            root.replying_to = None;
            root.media.clear();
            let mut roots = vec![root];
            for (id, count) in [("101", 0), ("102", 5), ("103", 6)] {
                let mut item = roots[0].clone();
                item.id = id.into();
                item.url = format!("https://x.com/Original/status/{id}");
                item.metrics.replies = Some(count);
                roots.push(item);
            }
            collected(roots)
        } else {
            collected(vec![])
        }
    });
    service.browser = Some(browser::load(data)?);
    let slot = now_ms() - DAY;
    for (from, to) in [(1, slot), (slot + 1, slot + DAY)] {
        let task = prepare(data, from, to)?.unwrap();
        execute_with(data, task, &service, fake_download, || {}).await?;
        assert!(crate::services::replies::list(data, "100")?
            .success
            .is_none());
    }
    let observed: i64 = db::open(data)?.query_row(
        "SELECT observed_ms FROM short_post_metrics WHERE post_id='102'",
        [],
        |row| row.get(0),
    )?;
    let candidates = |cutoff| {
        crate::repositories::replies::candidates(
            data,
            &["Original".into()],
            false,
            true,
            cutoff,
            5,
            5,
        )
    };
    // 未知、0、5 都延后；首次检查间隔刚好 6 小时时仍不入队。
    for cutoff in [observed - DAY / 4, observed] {
        let queue = candidates(cutoff)?;
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].id, "103");
    }
    let queue = candidates(observed + 1)?;
    assert_eq!(queue.len(), 4);
    assert!(queue.iter().all(|item| item.previous.is_none()));
    Ok(())
}

async fn fake_download(_: PostMedia, preview: bool) -> ImportResult<Vec<u8>> {
    Ok(if preview {
        b"\xff\xd8\xfffixture".to_vec()
    } else {
        b"\0\0\0\x14ftypfixture".to_vec()
    })
}

fn assert_scope(scope: FetchScope, from_ms: i64, to_ms: i64) {
    assert_eq!(scope, FetchScope::TimeRange { from_ms, to_ms });
}

#[tokio::test]
async fn prepare_and_execute_deduplicate_slots_and_posts_but_keep_source_accounts(
) -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    follow(data, "First")?;
    follow(data, "Second")?;
    follow(data, "Empty")?;
    let paused = follow(data, "Paused")?;
    account::set_collection_enabled(data, paused, false)?;
    account::follow(data, "https://youtube.com/@First", "", "")?;
    let service = fake(data, |request| {
        assert_scope(request.scope, 1_000, 2_000);
        match request.handle.as_str() {
            "First" | "Second" => {
                let mut shared = post("100");
                shared.quote = Some(Box::new(post("99")));
                shared.reposted_by = Some(author(&request.handle));
                collected(vec![shared.clone(), shared])
            }
            "Empty" => collected(vec![]),
            handle => panic!("unexpected author {handle}"),
        }
    });
    let prepared = prepare(data, 1_000, 2_000)?.unwrap();
    assert!(prepare(data, 1_000, 2_000)?.is_none());
    let task = short_post_service().history(data, false)?.pop().unwrap();
    assert_eq!(task.status, TaskStatus::Running);
    assert_eq!((task.total, task.completed, task.current), (3, 0, None));
    assert_eq!((task.from_ms, task.to_ms), (1_000, 2_000));
    assert!(short_post_service()
        .details(data, task.id)?
        .iter()
        .all(|a| a.status.is_none()));

    let progress = std::cell::RefCell::new(vec![]);
    execute_with(data, prepared, &service, fake_download, || {
        let task = &short_post_service().history(data, false).unwrap()[0];
        progress
            .borrow_mut()
            .push((task.current.clone().unwrap(), task.completed, task.added));
        // A writer can start as soon as current is visible, before the network call.
        db::open(data)
            .unwrap()
            .execute_batch("BEGIN IMMEDIATE; COMMIT;")
            .unwrap();
    })
    .await?;
    assert_eq!(
        progress.into_inner(),
        vec![
            ("First".into(), 0, 0),
            ("Second".into(), 1, 1),
            ("Empty".into(), 2, 1)
        ]
    );
    assert!(prepare(data, 1_500, 2_000)?.is_none());
    let task = short_post_service().history(data, false)?.pop().unwrap();
    assert_eq!(task.status, TaskStatus::Success);
    assert!(task.ended_ms.unwrap() >= task.started_ms);
    assert_eq!(
        (
            task.completed,
            task.success,
            task.failed,
            task.added,
            task.current
        ),
        (3, 3, 0, 1, None)
    );
    let authors = short_post_service().details(data, task.id)?;
    assert_eq!(
        authors
            .iter()
            .map(|a| (a.status, a.added))
            .collect::<Vec<_>>(),
        vec![
            (Some(TaskStatus::Success), 1),
            (Some(TaskStatus::Success), 0),
            (Some(TaskStatus::Success), 0),
        ]
    );

    let db = db::open(data)?;
    let payload: String = db.query_row(
        "SELECT payload FROM short_posts WHERE post_id='100'",
        [],
        |r| r.get(0),
    )?;
    let mut expected = post("100");
    expected.quote = Some(Box::new(post("99")));
    assert_eq!(serde_json::from_str::<ShortPost>(&payload)?, expected);
    let mut sources = db.prepare("SELECT f.handle,s.reposted_by_json FROM short_post_sources s JOIN followed_accounts f ON f.id=s.account_id ORDER BY f.id")?;
    let rows = sources.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(rows.len(), 2);
    for (i, handle) in ["First", "Second"].into_iter().enumerate() {
        assert_eq!(rows[i].0, handle);
        assert_eq!(
            serde_json::from_str::<PostAuthor>(&rows[i].1)?,
            author(handle)
        );
    }
    let metrics: (u32, String) = db.query_row(
        "SELECT count(*),min(metrics_json) FROM short_post_metrics",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    assert_eq!(metrics.0, 2);
    assert_eq!(
        serde_json::from_str::<PostMetrics>(&metrics.1)?,
        expected.metrics
    );
    assert_eq!(checkpoint(data, "Empty")?, (1_000, Some(2_000), None));
    Ok(())
}

type Checkpoint = (i64, Option<i64>, Option<String>);
fn checkpoint(data: &Path, handle: &str) -> ImportResult<Checkpoint> {
    Ok(db::open(data)?.query_row(
        "SELECT initial_from_ms,through_ms,last_error FROM account_sync s JOIN followed_accounts a ON a.id=s.account_id WHERE a.platform='x' AND a.handle=?1 AND s.content_type='post'",
        [handle], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)),
    )?)
}

#[tokio::test]
async fn partial_and_failed_batches_keep_failed_bounds_for_only_the_next_scheduled_run(
) -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    follow(data, "Complete")?;
    follow(data, "Partial")?;
    follow(data, "Failed")?;
    let service = fake(data, |request| {
        assert_scope(request.scope, 1_000, 2_000);
        match request.handle.as_str() {
            "Complete" => collected(vec![]),
            "Partial" => Box::pin(async {
                Ok(FetchResult {
                    posts: vec![post("100")],
                    warning: Some("获取后页失败".into()),
                })
            }),
            "Failed" => failure(),
            handle => panic!("unexpected author {handle}"),
        }
    });
    execute_with(
        data,
        prepare(data, 1_000, 2_000)?.unwrap(),
        &service,
        fake_download,
        || {},
    )
    .await?;
    let task = short_post_service().history(data, false)?.pop().unwrap();
    assert_eq!(
        (task.status, task.success, task.failed, task.added),
        (TaskStatus::Partial, 1, 2, 1)
    );
    let authors = short_post_service().details(data, task.id)?;
    assert_eq!(
        (
            authors[1].status,
            authors[1].added,
            authors[1].error.as_deref()
        ),
        (Some(TaskStatus::Failed), 1, Some("获取后页失败"))
    );
    assert_eq!(authors[2].error.as_deref(), Some("获取首页失败"));
    assert_eq!(checkpoint(data, "Complete")?, (1_000, Some(2_000), None));
    assert_eq!(
        checkpoint(data, "Partial")?,
        (1_000, None, Some("获取后页失败".into()))
    );
    assert_eq!(
        checkpoint(data, "Failed")?,
        (1_000, None, Some("获取首页失败".into()))
    );
    assert!(prepare(data, 1_000, 2_000)?.is_none());

    follow(data, "New")?;
    let service = fake(data, |request| {
        let from = match request.handle.as_str() {
            "Complete" | "New" => 2_000,
            _ => 1_000,
        };
        assert_scope(request.scope, from, 3_000);
        failure()
    });
    execute_with(
        data,
        prepare(data, 2_000, 3_000)?.unwrap(),
        &service,
        fake_download,
        || {},
    )
    .await?;
    let tasks = short_post_service().history(data, false)?;
    assert_eq!(short_post_service().history(data, true)?, tasks[..1]);
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[1].id, task.id);
    assert_eq!(
        (
            tasks[0].status,
            tasks[0].success,
            tasks[0].failed,
            tasks[0].added
        ),
        (TaskStatus::Failed, 0, 4, 0)
    );
    assert_eq!(checkpoint(data, "Complete")?.1, Some(2_000));
    assert_eq!(
        checkpoint(data, "New")?,
        (2_000, None, Some("获取首页失败".into()))
    );
    let service = fake(data, |request| {
        assert_scope(
            request.scope,
            if matches!(request.handle.as_str(), "Complete" | "New") {
                2_000
            } else {
                1_000
            },
            4_000,
        );
        collected(vec![])
    });
    execute_with(
        data,
        prepare(data, 3_000, 4_000)?.unwrap(),
        &service,
        fake_download,
        || {},
    )
    .await?;
    assert_eq!(checkpoint(data, "Partial")?, (1_000, Some(4_000), None));
    Ok(())
}

#[tokio::test]
async fn recover_marks_running_authors_interrupted_without_replaying_claimed_slots(
) -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    follow(data, "Complete")?;
    follow(data, "Active")?;
    follow(data, "Pending")?;
    let service = fake(data, |request| match request.handle.as_str() {
        "Complete" => collected(vec![post("100")]),
        "Active" => Box::pin(std::future::pending()),
        handle => panic!("unexpected author {handle}"),
    });
    let prepared = prepare(data, 1_000, 2_000)?.unwrap();
    let id = prepared.id;
    let mut run = Box::pin(execute_with(data, prepared, &service, fake_download, || {}));
    poll_fn(|cx| {
        assert!(run.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    assert_eq!(
        short_post_service().history(data, false)?[0]
            .current
            .as_deref(),
        Some("Active")
    );
    drop(run);

    short_post_service().recover(data)?;
    let tasks = short_post_service().history(data, false)?;
    assert_eq!(
        (
            tasks[0].status,
            tasks[0].completed,
            tasks[0].added,
            &tasks[0].current
        ),
        (TaskStatus::Interrupted, 1, 1, &None)
    );
    assert!(tasks[0].error.is_some());
    let authors = short_post_service().details(data, id)?;
    assert_eq!(authors[0].status, Some(TaskStatus::Success));
    assert_eq!(authors[1].status, Some(TaskStatus::Interrupted));
    assert_eq!(authors[2].status, None);
    assert!(prepare(data, 1_000, 2_000)?.is_none());
    short_post_service().recover(data)?;
    assert_eq!(short_post_service().history(data, false)?, tasks);

    let unstarted = prepare(data, 2_000, 3_000)?.unwrap();
    let ranges = short_post_service().details(data, unstarted.id)?;
    assert_eq!(
        ranges.iter().map(|a| a.from_ms).collect::<Vec<_>>(),
        vec![2_000, 1_000, 1_000]
    );
    drop(unstarted);
    short_post_service().recover(data)?;
    assert_eq!(
        (
            short_post_service().history(data, false)?[0].status,
            short_post_service().history(data, false)?[0].completed
        ),
        (TaskStatus::Interrupted, 0)
    );
    assert!(prepare(data, 2_000, 3_000)?.is_none());
    Ok(())
}

#[tokio::test]
async fn author_write_failure_rolls_back_new_media_posts_sources_metrics_and_checkpoint(
) -> ImportResult<()> {
    use std::fs;
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    follow(data, "Broken")?;
    follow(data, "Next")?;
    let service = fake(data, |request| match request.handle.as_str() {
        "Broken" => collected(vec![post("101")]),
        "Next" => collected(vec![]),
        handle => panic!("unexpected author {handle}"),
    });
    execute_with(
        data,
        prepare(data, 1_000, 2_000)?.unwrap(),
        &service,
        fake_download,
        || {},
    )
    .await?;
    let db = db::open(data)?;
    let archived = data.join("采集数据/X短文/101");
    let files = || -> ImportResult<Vec<_>> {
        let mut files = fs::read_dir(&archived)?
            .map(|entry| {
                let entry = entry?;
                Ok((entry.file_name(), fs::read(entry.path())?))
            })
            .collect::<std::io::Result<Vec<_>>>()?;
        files.sort();
        Ok(files)
    };
    let prior_files = files()?;
    let prior_payload: String = db.query_row(
        "SELECT payload FROM short_posts WHERE post_id='101'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(prior_files.len(), 2);
    db.execute_batch(
        "CREATE TRIGGER break_short_metrics BEFORE INSERT ON short_post_metrics
      WHEN new.post_id='102' BEGIN SELECT RAISE(ABORT,'metrics error'); END;",
    )?;
    let service = fake(data, |request| match request.handle.as_str() {
        "Broken" => {
            let mut refresh = post("101");
            refresh.text = "new text".into();
            refresh.media[0].url = Some("https://video.twimg.com/new.mp4".into());
            collected(vec![refresh, post("102")])
        }
        "Next" => collected(vec![post("103")]),
        handle => panic!("unexpected author {handle}"),
    });
    execute_with(
        data,
        prepare(data, 2_000, 3_000)?.unwrap(),
        &service,
        fake_download,
        || {},
    )
    .await?;
    let task = short_post_service().history(data, true)?.pop().unwrap();
    assert_eq!(
        (task.status, task.completed, task.added),
        (TaskStatus::Partial, 2, 1)
    );
    for table in ["short_posts", "short_post_sources", "short_post_metrics"] {
        let ids = db.query_row(
            &format!(
                "SELECT group_concat(post_id) FROM (SELECT post_id FROM {table} ORDER BY post_id)"
            ),
            [],
            |r| r.get::<_, String>(0),
        )?;
        assert_eq!(ids, "101,103");
    }
    assert_eq!(files()?, prior_files);
    assert_eq!(
        db.query_row(
            "SELECT payload FROM short_posts WHERE post_id='101'",
            [],
            |r| r.get::<_, String>(0)
        )?,
        prior_payload
    );
    let root = data.join("采集数据/X短文");
    assert_eq!(fs::read_dir(root.join("102"))?.count(), 0);
    assert_eq!(fs::read_dir(root.join("103"))?.count(), 2);
    let (_, through, error) = checkpoint(data, "Broken")?;
    assert_eq!(through, Some(2_000));
    assert!(error.unwrap().contains("metrics error"));
    assert_eq!(checkpoint(data, "Next")?, (1_000, Some(3_000), None));
    Ok(())
}

#[tokio::test]
async fn scheduled_batches_rotate_by_attempt_and_keep_the_first_window() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let zulu = follow(data, "Zulu")?;
    let yankee = follow(data, "Yankee")?;
    let delta = follow(data, "Delta")?;
    let charlie = follow(data, "Charlie")?;
    let bravo = follow(data, "Bravo")?;
    account::set_collection_enabled(data, follow(data, "Paused")?, false)?;
    account::unfollow(data, follow(data, "Unfollowed")?)?;
    account::follow_with_youtube(data, "https://youtube.com/@Zulu", "", "", Some(true))?;
    let db = db::open(data)?;
    db.execute(
        "INSERT INTO account_sync VALUES (?1,'article',500,800,900,NULL)",
        [delta],
    )?;
    let snapshot = || -> ImportResult<Vec<_>> {
        let mut stmt = db.prepare(
            "SELECT account_id,initial_from_ms,through_ms,last_attempt_ms FROM account_sync
             WHERE content_type='post' ORDER BY account_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, Option<i64>>(3)?,
            ))
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    };
    let claim = |from, to| {
        short_post_service().prepare_scheduled(
            data,
            try_lease(data)?.unwrap(),
            from,
            to,
            2.try_into()?,
        )
    };
    let assert_targets = |task: &Prepared, expected: &[(i64, i64)]| {
        assert_eq!(
            task.targets
                .iter()
                .map(|t| (t.account_id, t.from_ms))
                .collect::<Vec<_>>(),
            expected
        );
    };
    let task = claim(1_000, 2_000)?.unwrap();
    assert_targets(&task, &[(zulu, 1_000), (yankee, 1_000)]);
    assert_eq!(
        snapshot()?,
        [zulu, yankee, delta, charlie, bravo].map(|id| (id, 1_000, None, None))
    );
    assert_eq!(
        execute_with(
            data,
            task,
            &fake(data, |r| {
                assert_scope(r.scope, 1_000, 2_000);
                if r.handle == "Zulu" {
                    failure()
                } else {
                    collected(vec![])
                }
            }),
            fake_download,
            || {}
        )
        .await?,
        TaskStatus::Partial
    );
    let first = snapshot()?;
    assert_eq!(first[0].2, None);
    assert_eq!(first[1].2, Some(2_000));
    assert!(first[0].3.is_some() && first[1].3.is_some());

    let manual =
        short_post_service().prepare_authors(data, manual_lease(data)?, None, 1_500..=2_600)?;
    assert_eq!(manual.targets.len(), 5);
    execute_with(
        data,
        manual,
        &fake(data, |r| {
            assert_scope(r.scope, 1_500, 2_600);
            collected(vec![])
        }),
        fake_download,
        || {},
    )
    .await?;
    assert_eq!(snapshot()?, first);

    // Make ties and relative ordering independent of real clock resolution.
    db.execute(
        "UPDATE account_sync SET last_attempt_ms=50 WHERE content_type='post' AND last_attempt_ms IS NOT NULL", [],
    )?;
    let task = claim(2_000, 3_000)?.unwrap();
    assert_targets(&task, &[(delta, 1_000), (charlie, 1_000)]);
    execute_with(
        data,
        task,
        &fake(data, |r| {
            assert_scope(r.scope, 1_000, 3_000);
            collected(vec![])
        }),
        fake_download,
        || {},
    )
    .await?;
    db.execute(
        "UPDATE account_sync SET last_attempt_ms=100 WHERE content_type='post' AND account_id IN (?1,?2)",
        [delta, charlie],
    )?;

    let task = claim(3_000, 4_000)?.unwrap();
    assert_targets(&task, &[(bravo, 1_000), (zulu, 1_000)]);
    execute_with(
        data,
        task,
        &fake(data, |r| {
            assert_scope(r.scope, 1_000, 4_000);
            collected(vec![])
        }),
        fake_download,
        || {},
    )
    .await?;
    assert_eq!(checkpoint(data, "Zulu")?, (1_000, Some(4_000), None));

    let task = claim(4_000, 5_000)?.unwrap();
    assert_targets(&task, &[(yankee, 2_000), (delta, 3_000)]);
    task.abandon(data)?;
    Ok(())
}

#[tokio::test]
async fn manual_author_windows_do_not_read_or_change_scheduled_checkpoints() -> ImportResult<()> {
    use crate::models::short_post::TaskTrigger;
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let first = follow(data, "First")?;
    let second = follow(data, "Second")?;
    let paused = follow(data, "Paused")?;
    account::set_collection_enabled(data, paused, false)?;
    assert!(short_post_service()
        .prepare_authors(
            data,
            manual_lease(data)?,
            Some(&["Paused".into()]),
            1_000..=2_000
        )
        .is_err());
    assert!(short_post_service().history(data, false)?.is_empty());

    let db = db::open(data)?;
    db.execute(
        "INSERT INTO account_sync VALUES (?1,'post',500,2500,2600,'previous failure')",
        [first],
    )?;
    let stored = || {
        db.query_row(
            "SELECT initial_from_ms,through_ms,last_attempt_ms,last_error FROM account_sync
             WHERE account_id=?1 AND content_type='post'",
            [first],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                ))
            },
        )
    };
    let before = stored()?;
    let task = short_post_service().prepare_authors(
        data,
        manual_lease(data)?,
        Some(&["first".into()]),
        1_000..=2_000,
    )?;
    let id = task.id;
    assert_eq!(
        execute_with(
            data,
            task,
            &fake(data, |r| {
                assert_eq!(r.handle, "First");
                assert_scope(r.scope, 1_000, 2_000);
                collected(vec![])
            }),
            fake_download,
            || {},
        )
        .await?,
        TaskStatus::Success
    );
    assert_eq!(stored()?, before);
    let short = &short_post_service().history(data, true)?[0];
    assert_eq!(
        (short.trigger, short.from_ms, short.to_ms),
        (TaskTrigger::Manual, 1_000, 2_000)
    );
    let records = short_post_service().details(data, id)?;
    assert_eq!(
        (records[0].from_ms, records[0].covered_through_ms),
        (1_000, None)
    );

    let task =
        short_post_service().prepare_authors(data, manual_lease(data)?, None, 1_200..=3_000)?;
    assert_eq!(task.targets.len(), 2);
    assert_eq!(
        execute_with(
            data,
            task,
            &fake(data, |r| {
                assert_scope(r.scope, 1_200, 3_000);
                if r.handle == "First" {
                    failure()
                } else {
                    collected(vec![])
                }
            }),
            fake_download,
            || {},
        )
        .await?,
        TaskStatus::Partial
    );
    assert_eq!(stored()?, before);
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM account_sync WHERE account_id=?1",
            [second],
            |r| r.get::<_, i64>(0)
        )?,
        0
    );

    let scheduled = prepare(data, 600, 3_100)?.unwrap();
    assert_eq!(
        execute_with(
            data,
            scheduled,
            &fake(data, |r| {
                assert_scope(
                    r.scope,
                    if r.handle == "First" { 2_500 } else { 600 },
                    3_100,
                );
                collected(vec![])
            }),
            fake_download,
            || {},
        )
        .await?,
        TaskStatus::Success
    );
    assert_eq!(checkpoint(data, "First")?, (500, Some(3_100), None));
    assert_eq!(checkpoint(data, "Second")?, (600, Some(3_100), None));
    Ok(())
}

#[tokio::test]
async fn covered_scheduled_window_does_not_rewind_or_replace_checkpoint() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let account_id = follow(data, "First")?;
    let task = prepare(data, 1_000, 3_000)?.unwrap();
    execute_with(
        data,
        task,
        &fake(data, |_| collected(vec![])),
        fake_download,
        || {},
    )
    .await?;
    let db = db::open(data)?;
    let stored = || {
        db.query_row("SELECT through_ms,last_attempt_ms,last_error FROM account_sync WHERE account_id=?1 AND content_type='post'", [account_id], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, row.get::<_, Option<String>>(2)?)))
    };
    let before = stored()?;
    let task = prepare(data, 1_000, 2_000)?.unwrap();
    let id = task.id;
    let result = execute_with(
        data,
        task,
        &fake(data, |_| panic!("already covered: no fetch")),
        fake_download,
        || {},
    )
    .await?;
    assert_eq!(result, TaskStatus::Success);
    let record = &short_post_service().details(data, id)?[0];
    assert_eq!(
        (record.to_ms, record.covered_through_ms),
        (2_000, Some(3_000))
    );
    assert_eq!(stored()?, before);
    Ok(())
}
