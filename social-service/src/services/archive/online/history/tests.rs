use super::*;
use crate::{
    db,
    models::{
        batch::{Attempt, Round, Trigger},
        browser::Browser,
    },
};

#[test]
fn migration_keeps_legacy_error_without_inventing_a_run() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    let db = rusqlite::Connection::open(data.join("library.sqlite"))?;
    db.execute_batch(include_str!(
        "../../../../../../social-dao/src/migrations/001_library.sql"
    ))?;
    db.execute_batch(include_str!(
        "../../../../../../social-dao/src/migrations/002_author_sync.sql"
    ))?;
    db.execute_batch(include_str!(
        "../../../../../../social-dao/src/migrations/003_followed_accounts.sql"
    ))?;
    db.execute_batch("INSERT INTO followed_accounts(id,platform,handle,handle_key,display_name,profile_url,is_following,collection_enabled) VALUES(1,'x','Test','test','Test','https://x.com/Test',1,1);
    INSERT INTO account_sync VALUES(1,'article',100,NULL,200,'加载失败');")?;
    drop(db);
    for _ in 0..2 {
        article_service().recover(data)?;
        let history = article_service().history_list(data)?;
        assert_eq!(history.pending, ["test"]);
        assert_eq!(history.prior[0].message, "加载失败");
        assert!(history.records.is_empty());
    }
    crate::repositories::archive::sync::finish(data, 1, Some(300), None)?;
    assert!(article_service().history_list(data)?.pending.is_empty());
    Ok(())
}

#[test]
fn ipc_discovery_and_overall_status_preserve_distinct_denominators() {
    use crate::models::{batch::MediaStatus, metrics::Review};
    let make = |state, review| {
        evaluate(Record {
            id: 1,
            state,
            review,
            ended: None,
            unresolved: vec![],
            media: MediaStatus {
                remaining: 0,
                articles: 0,
                planned: None,
                saved: 0,
                unverified: false,
            },
            round: Round {
                trigger: Trigger::Scheduled,
                specified: false,
                browser: Browser::Docker,
                started: 42,
                handles: vec!["a".into(), "b".into()],
                source: None,
                added: 0,
                outcomes: [
                    ("a".into(), Outcome::Failed),
                    ("b".into(), Outcome::Skipped),
                ]
                .into(),
            },
        })
    };
    let no_review = make(RunState::Finished, None);
    assert_eq!(
        no_review.counts,
        AuthorCounts {
            success: 0,
            failed: 1,
            skipped: 1
        }
    );
    assert_eq!(no_review.overall, TaskStatus::Partial);
    let reviewed = make(RunState::Finished, Some(Review::default()));
    assert_eq!(reviewed.discovery, TaskStatus::Partial);
    assert_eq!(reviewed.overall, TaskStatus::Failed);
    let success = Review {
        planned: 1,
        success: 1,
        ..Default::default()
    };
    assert_eq!(
        make(RunState::Finished, Some(success.clone())).overall,
        TaskStatus::Partial
    );
    for (state, expected) in [
        (RunState::Interrupted, TaskStatus::Interrupted),
        (RunState::Stopped, TaskStatus::Stopped),
        (RunState::Running, TaskStatus::Running),
    ] {
        let row = make(state, Some(success.clone()));
        assert_eq!((row.discovery, row.overall), (expected, expected));
    }
}

#[test]
fn recover_only_abandoned_round_and_rollback_failed_attempt() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path();
    let lease = store::lease(data)?.unwrap();
    let mut round = Round {
        trigger: Trigger::Manual,
        specified: false,
        browser: Browser::Docker,
        started: 42,
        handles: vec!["test".into()],
        source: None,
        added: 0,
        outcomes: Default::default(),
    };
    let id = store::begin(data, &round)?;
    article_service().recover(data)?;
    assert_eq!(
        article_service().history_list(data)?.records[0].state,
        RunState::Running
    );
    let db = db::open(data)?;
    db.execute_batch("CREATE TRIGGER reject_summary BEFORE UPDATE OF snapshot ON batch_runs BEGIN SELECT RAISE(ABORT, 'failed'); END;")?;
    let attempt = Attempt {
        sequence: 1,
        at: 50,
        handle: "test".into(),
        retry: false,
        outcome: Outcome::Retry,
        message: Some("超时".into()),
        report: None,
        images: 0,
        image_labels: vec![],
    };
    round.outcomes.insert("test".into(), Outcome::Retry);
    assert!(store::append(data, id, &round, &attempt, &[]).is_err());
    assert!(article_service().details(data, id)?.is_empty());
    db.execute_batch("DROP TRIGGER reject_summary")?;
    store::append(data, id, &round, &attempt, &[])?;
    drop(lease);
    article_service().recover(data)?;
    article_service().recover(data)?;
    let history = article_service().history_list(data)?;
    assert_eq!(history.records[0].state, RunState::Interrupted);
    assert_eq!(history.records[0].ended, None);
    assert_eq!(history.pending, ["test"]);
    assert_eq!(article_service().details(data, id)?.len(), 1);
    Ok(())
}
