use super::*;
use crate::db::{connect, startup, target, MIGRATIONS};
use tempfile::tempdir;

mod bilibili;

fn seed(dir: &Path, at: usize) -> DbResult<Connection> {
    let db = connect(dir)?;
    for (index, (_, sql)) in MIGRATIONS[..at].iter().enumerate() {
        db.execute_batch(sql)?;
        assert!(db.is_autocommit());
        assert_eq!(version(&db)?, index as i64 + 1);
    }
    Ok(db)
}

#[test]
fn v15_adds_empty_reply_storage_without_changing_posts() -> DbResult<()> {
    let dir = tempdir()?;
    let data = dir.path();
    let db = seed(data, 15)?;
    db.execute(
        "INSERT INTO short_posts(post_id,payload) VALUES('10','{}')",
        [],
    )?;
    drop(db);
    for _ in 0..2 {
        let _lock = startup(data)?;
        let db = connect(data)?;
        let counts:(i64,i64,i64)=db.query_row("SELECT (SELECT count(*) FROM short_posts WHERE post_id='10'),(SELECT count(*) FROM x_replies),(SELECT count(*) FROM x_reply_scans)",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        assert_eq!(counts, (1, 0, 0));
    }
    assert_eq!(snapshots(data)?.len(), 1);
    Ok(())
}

#[test]
fn v16_upgrade_keeps_reply_history_and_starts_unfinished() -> DbResult<()> {
    let dir = tempdir()?;
    let db = seed(dir.path(), 16)?;
    db.execute_batch("INSERT INTO x_reply_scans VALUES('10',123,NULL); INSERT INTO x_replies VALUES('10','11','10','{}');")?;
    drop(db);
    for _ in 0..2 {
        let _lock = startup(dir.path())?;
        let db = connect(dir.path())?;
        let count: i64 = db.query_row("SELECT count(*) FROM x_reply_scans JOIN x_replies USING(root_id) WHERE last_attempt_ms=123 AND platform_count IS NULL AND finished=0 AND post_id='11'",[], |r|r.get(0))?;
        assert_eq!(count, 1);
    }
    Ok(())
}

fn snapshots(dir: &Path) -> DbResult<Vec<PathBuf>> {
    Ok(fs::read_dir(dir.join("backups"))?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<Result<_, _>>()?)
}

#[test]
fn v14_youtube_attempts_preserve_restrictions_across_interruption() -> DbResult<()> {
    use crate::models::youtube::{Restriction, RestrictionEvent};
    use crate::repositories::youtube::Youtube;
    let dir = tempdir()?;
    let data = dir.path();
    let old = seed(data, 14)?;
    old.execute_batch(
        "INSERT INTO youtube_tasks(id,kind,trigger,started_ms,status) VALUES(1,'channels','manual',100,'running');
         INSERT INTO youtube_attempts(task_id,sequence,stage,video_id,target_name,automatic_retry,status,reason)
         VALUES(1,1,'metrics','old','旧视频',0,'failed','旧错误'),(1,2,'metrics','new','新视频',0,'running',NULL);",
    )?;
    drop(old);
    drop(startup(data)?);
    let event = RestrictionEvent {
        at_ms: 101,
        reason: Restriction::Http429,
        paused: false,
    };
    Youtube::open(data)?.record_restriction(1, &event)?;
    drop(startup(data)?);
    assert_eq!(Youtube::open(data)?.recover(false)?, 1);
    let attempts = Youtube::open(data)?.details(1)?.unwrap().attempts;
    assert!(attempts[0].restrictions.is_empty());
    assert_eq!(attempts[0].result.reason.as_deref(), Some("旧错误"));
    assert_eq!(attempts[1].restrictions, [event]);
    assert_eq!(
        attempts[1].result.reason.as_deref(),
        Some("上次退出时 YouTube 任务未完成")
    );
    Ok(())
}

#[test]
fn v8_to_v9_preserves_archive_and_enforces_single_config() -> DbResult<()> {
    let dir = tempdir()?;
    let d = dir.path();
    let old = seed(d, 8)?;
    crate::repositories::archive::external::seed_archive(&old)?;
    drop(old);
    drop(startup(d)?);
    drop(startup(d)?);
    assert_eq!(snapshots(d)?.len(), 1);
    let db = connect(d)?;
    assert_eq!(version(&db)?, target());
    for (table, count) in [
        ("articles", 4),
        ("article_versions", 2),
        ("blocks", 3),
        ("favorites", 1),
        ("metric_snapshots", 4),
        ("followed_accounts", 3),
        ("manual_tasks", 1),
        ("api_service_config", 0),
    ] {
        assert_eq!(
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                .get::<_, i64>(0))?,
            count
        );
    }
    assert_eq!(db.query_row("SELECT title FROM article_versions WHERE version_id=(SELECT current_version_id FROM articles WHERE article_id='1')",[],|r|r.get::<_,String>(0))?,"Rust 最新");
    for (id, enabled, port) in [(2, 1, 18321), (1, 2, 18321), (1, 1, 1023), (1, 0, 65536)] {
        assert!(db
            .execute(
                "INSERT INTO api_service_config(id,enabled,port,updated_ms) VALUES(?,?,?,0)",
                [id, enabled, port]
            )
            .is_err());
    }
    db.execute(
        "INSERT INTO api_service_config(id,updated_ms) VALUES(1,0)",
        [],
    )?;
    assert!(db
        .execute(
            "INSERT INTO api_service_config(id,updated_ms) VALUES(1,0)",
            []
        )
        .is_err());
    Ok(())
}

#[test]
fn v9_to_v10_preserves_current_and_historical_blocks_without_backfill() -> DbResult<()> {
    use crate::repositories::archive::{external::seed_archive, Library};

    let dir = tempdir()?;
    let data = dir.path();
    let old = seed(data, 9)?;
    seed_archive(&old)?;
    old.execute_batch(
        "INSERT INTO article_version_blocks(version_id,position,kind,text_content,relative_file)
         VALUES (1,0,'text','旧正文',NULL),(1,1,'image',NULL,'old.jpg');
         INSERT INTO article_version_blocks(version_id,position,kind,text_content,relative_file,source_url,missing_reason)
         SELECT 2,position,kind,text_content,relative_file,source_url,missing_reason
         FROM blocks WHERE article_id='1';",
    )?;
    drop(old);

    drop(startup(data)?);
    drop(startup(data)?);
    assert_eq!(snapshots(data)?.len(), 1);
    let db = connect(data)?;
    assert_eq!(version(&db)?, target());
    for table in ["blocks", "article_version_blocks"] {
        assert!(!db
            .prepare(&format!(
                "SELECT 1 FROM {table} WHERE format_json IS NOT NULL"
            ))?
            .exists([])?);
    }
    let lib = Library::open(data)?;
    let current = lib.detail("1")?;
    let prior = lib.version_detail("1", 1)?;
    assert!(current.blocks == lib.version_detail("1", 2)?.blocks);
    assert_eq!(current.blocks[0].text.as_deref(), Some("新正文"));
    assert_eq!(current.blocks[1].file.as_deref(), Some("secret.jpg"));
    assert_eq!(current.blocks[2].kind, "video");
    assert_eq!(prior.blocks[0].text.as_deref(), Some("旧正文"));
    assert_eq!(prior.blocks[1].file.as_deref(), Some("old.jpg"));
    assert!(current
        .blocks
        .iter()
        .chain(&prior.blocks)
        .all(|b| b.format.is_none()));
    assert!(lib.versions(data, "1")?[0].is_latest);
    assert_eq!(lib.versions(data, "1")?[0].version_id, 2);
    Ok(())
}

#[test]
fn every_version_upgrades_once_and_backups_can_be_restored() -> DbResult<()> {
    for from in 0..=MIGRATIONS.len() {
        let tmp = tempdir()?;
        let dir = tmp.path();
        let old = seed(dir, from)?;
        let before = schema(&old)?;
        drop(old);
        drop(startup(dir)?);
        drop(startup(dir)?);
        assert_eq!(version(&connect(dir)?)?, target());
        if from == 0 || from == MIGRATIONS.len() {
            assert!(!dir.join("backups").exists());
        } else {
            let backups = snapshots(dir)?;
            assert_eq!(backups.len(), 1);
            let restore = tempdir()?;
            fs::copy(&backups[0], restore.path().join("library.sqlite"))?;
            let restored = connect(restore.path())?;
            assert_eq!(version(&restored)?, from as i64);
            assert_eq!(schema(&restored)?, before);
            integrity(&restored)?;
            drop(startup(restore.path())?);
        }
    }
    Ok(())
}

#[test]
fn v5_wal_data_survives_backup_and_upgrade() -> DbResult<()> {
    let tmp = tempdir()?;
    let db = seed(tmp.path(), 5)?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL; INSERT INTO batch_runs VALUES(42,'{}','finished',100,NULL,0);",
    )?;
    drop(startup(tmp.path())?);
    let copy = Connection::open(&snapshots(tmp.path())?[0])?;
    assert_eq!(version(&copy)?, 5);
    for connection in [&db, &copy] {
        assert_eq!(
            connection.query_row("SELECT count(*) FROM batch_runs WHERE id=42", [], |r| r
                .get::<_, i64>(0))?,
            1
        );
    }
    Ok(())
}

#[test]
fn failed_step_rolls_back_and_retry_preserves_first_snapshot() -> DbResult<()> {
    let tmp = tempdir()?;
    let dir = tmp.path();
    let db = seed(dir, 5)?;
    let mut broken = MIGRATIONS.to_vec();
    broken[6].1 = "BEGIN IMMEDIATE; CREATE TABLE unfinished(id); INSERT INTO account_seed VALUES(1); PRAGMA user_version=7; SELECT * FROM missing; COMMIT;";
    let error = prepare(dir, &db, &broken).unwrap_err().to_string();
    assert!(
        error.contains("007_manual_tasks.sql")
            && error.contains("当前 V6")
            && error.contains("library-v5-")
    );
    assert_eq!(version(&db)?, 6);
    assert!(db.is_autocommit());
    assert!(!db.prepare("SELECT 1 FROM account_seed")?.exists([])?);
    assert!(db.prepare("SELECT * FROM unfinished").is_err());
    let original = snapshots(dir)?.pop().unwrap();
    drop(startup(dir)?);
    assert_eq!(version(&db)?, target());
    assert!(original.exists());
    assert_eq!(snapshots(dir)?.len(), 2);
    Ok(())
}

#[test]
fn backup_failure_blocks_writes_and_competing_client_is_rejected() -> DbResult<()> {
    let tmp = tempdir()?;
    let dir = tmp.path();
    let db = seed(dir, 5)?;
    fs::write(dir.join("backups"), "blocked")?;
    assert!(startup(dir).unwrap_err().to_string().contains("备份"));
    assert_eq!(version(&db)?, 5);
    fs::remove_file(dir.join("backups"))?;
    let lock = startup(dir)?;
    assert!(startup(dir).unwrap_err().to_string().contains("锁定"));
    drop(lock);
    drop(startup(dir)?);
    assert_eq!(snapshots(dir)?.len(), 1);
    Ok(())
}

#[test]
fn wrong_schema_and_invalid_or_newer_versions_are_never_migrated() -> DbResult<()> {
    for n in [-1, 0, 5, target(), target() + 1] {
        let tmp = tempdir()?;
        let db = connect(tmp.path())?;
        db.execute_batch("CREATE TABLE other_branch(id);")?;
        db.pragma_update(None, "user_version", n)?;
        let error = startup(tmp.path()).unwrap_err().to_string();
        if n > target() {
            assert!(error.contains("升级客户端"));
        }
        assert_eq!(version(&db)?, n);
        assert!(!tmp.path().join("backups").exists());
    }
    Ok(())
}

#[test]
fn committed_but_invalid_data_is_rechecked_on_next_start() -> DbResult<()> {
    let tmp = tempdir()?;
    let db = seed(tmp.path(), MIGRATIONS.len() - 1)?;
    let mut bad = MIGRATIONS.to_vec();
    let last = bad.last_mut().unwrap();
    let sql = format!(
        "{} PRAGMA foreign_keys=OFF; INSERT INTO favorites VALUES ('404',1);",
        last.1
    );
    last.1 = &sql;
    assert!(prepare(tmp.path(), &db, &bad)
        .unwrap_err()
        .to_string()
        .contains("外键"));
    assert_eq!(version(&db)?, target());
    assert!(startup(tmp.path())
        .unwrap_err()
        .to_string()
        .contains("外键"));
    assert_eq!(snapshots(tmp.path())?.len(), 1);
    Ok(())
}

#[test]
fn rotation_keeps_latest_five_and_manual_files() -> DbResult<()> {
    let tmp = tempdir()?;
    for i in 1..=7 {
        fs::write(
            tmp.path()
                .join(format!("library-v{i}-20261220-10300{i}-000000000.sqlite")),
            "",
        )?;
    }
    let manual = tmp.path().join("library-v1-manual.sqlite");
    fs::write(&manual, "")?;
    rotate(tmp.path())?;
    assert!(manual.exists());
    assert_eq!(fs::read_dir(tmp.path())?.count(), 6);
    assert!(!tmp
        .path()
        .join("library-v2-20261220-103002-000000000.sqlite")
        .exists());
    Ok(())
}

#[test]
fn v7_articles_become_initial_versions_with_reliable_or_unknown_pull_time() -> DbResult<()> {
    let tmp = tempdir()?;
    let dir = tmp.path();
    let db = seed(dir, 7)?;
    db.execute_batch(
        "INSERT INTO followed_accounts(id,platform,handle,handle_key,display_name,profile_url,is_following,collection_enabled)
         VALUES (1,'x','Alice','alice','Alice','https://x.com/Alice',1,0);
         INSERT INTO account_sync VALUES (1,'article',1000,5000,6000,NULL);
         INSERT INTO articles VALUES
           ('1','https://x.com/alice/status/1','@alice','Alice','初版1','正文1',NULL,'full',100,'2026-12-01T00:00:00Z','/root','Alice/1'),
           ('2','https://x.com/alice/status/2','@alice','Alice','初版2','正文2',NULL,'full',200,'2026-12-02T00:00:00Z','/root','Alice/2'),
           ('3','https://x.com/alice/status/3','@alice','Alice','仅互动','正文3',NULL,'full',300,'2026-12-03T00:00:00Z','/root','Alice/3'),
           ('4','https://x.com/alice/status/4','@alice','Alice','仅摘录','','摘录内容','excerpt',400,'2026-12-04T00:00:00Z','/root','Alice/4'),
           ('5','https://x.com/alice/status/5','@alice','Alice','无快照','正文5',NULL,'full',500,'2026-12-05T00:00:00Z','/root','Alice/5');
         INSERT INTO blocks VALUES
           ('1',0,'text','正文1',NULL,NULL,NULL),
           ('1',1,'image','NULL',NULL,NULL,'未保存');
         UPDATE blocks SET text_content=NULL WHERE article_id='1' AND position=1;
         INSERT INTO favorites VALUES ('1', 999);
         INSERT INTO metric_snapshots VALUES
           ('1',1001,'2026-12-01T01:00:00Z',10,1,2,3,4,'{}',NULL,NULL,'initial'),
           ('1',9001,'2026-12-10T01:00:00Z',99,9,9,9,9,'{}',NULL,NULL,'manual'),
           ('2',2002,'2026-12-02T01:00:00Z',20,2,2,2,2,'{}',NULL,NULL,NULL),
           ('2',9002,'2026-12-10T02:00:00Z',88,8,8,8,8,'{}',NULL,NULL,'manual'),
           ('3',9003,'2026-12-10T03:00:00Z',77,7,7,7,7,'{}',NULL,NULL,'manual'),
           ('4',9004,'2026-12-10T04:00:00Z',66,6,6,6,6,'{}',NULL,NULL,'manual');",
    )?;
    drop(db);

    drop(startup(dir)?);
    drop(startup(dir)?);

    let upgraded = connect(dir)?;
    assert_eq!(version(&upgraded)?, target());
    assert_eq!(snapshots(dir)?.len(), 1);
    assert_eq!(
        upgraded.query_row("SELECT count(*) FROM article_versions", [], |r| r
            .get::<_, i64>(0))?,
        5
    );
    assert_eq!(
        upgraded.query_row(
            "SELECT count(*) FROM articles WHERE current_version_id IS NULL",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        0
    );
    for (id, expected_ms) in [
        ("1", Some(1001_i64)),
        ("2", Some(2002_i64)),
        ("3", None),
        ("4", None),
        ("5", None),
    ] {
        let got: Option<i64> = upgraded.query_row(
            "SELECT v.collected_ms FROM articles a
             JOIN article_versions v ON v.version_id = a.current_version_id
             WHERE a.article_id = ?1",
            [id],
            |r| r.get(0),
        )?;
        assert_eq!(got, expected_ms, "article {id}");
    }
    assert_eq!(
        upgraded.query_row(
            "SELECT count(*) FROM article_version_blocks b
             JOIN articles a ON a.current_version_id = b.version_id
             WHERE a.article_id = '1'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        2
    );
    assert_eq!(
        upgraded.query_row(
            "SELECT count(*) FROM favorites WHERE article_id='1'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        1
    );
    assert_eq!(
        upgraded.query_row(
            "SELECT through_ms FROM account_sync WHERE account_id=1",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        5000
    );
    Ok(())
}

#[test]
fn v10_short_post_migration_keeps_long_article_history_and_checkpoints() -> DbResult<()> {
    let tmp = tempdir()?;
    let dir = tmp.path();
    let db = seed(dir, 10)?;
    db.execute_batch(
        "INSERT INTO followed_accounts(id,platform,handle,handle_key,display_name,profile_url,is_following,collection_enabled)
         VALUES (1,'x','Alice','alice','Alice','https://x.com/Alice',1,1);
         INSERT INTO account_sync VALUES (1,'article',1000,5000,6000,'旧长文错误');
         INSERT INTO batch_runs(id,snapshot,state,ended_ms) VALUES (1,'{}','finished',6000);
         INSERT INTO articles(article_id,source_url,author_handle,author_name,title,body,content_state,archive_root,relative_dir)
         VALUES ('1','https://x.com/Alice/status/1','@Alice','Alice','旧标题','旧正文','full','/root','Alice/1');
         INSERT INTO favorites VALUES ('1',7000);",
    )?;
    drop(db);

    drop(startup(dir)?);
    assert!(crate::repositories::short_post::history(dir, false)?.is_empty());
    let (_, authors) = crate::repositories::short_post::prepare(
        dir,
        3_000,
        4_000,
        4_100,
        crate::repositories::short_post::TaskSource::Scheduled {
            account_ids: &[1],
            batch_size: 1.try_into()?,
        },
    )?
    .unwrap();
    assert_eq!((authors[0].account_id, authors[0].from_ms), (1, 3_000));
    drop(startup(dir)?);
    let upgraded = connect(dir)?;
    assert_eq!(version(&upgraded)?, target());
    assert_eq!(snapshots(dir)?.len(), 1);
    let saved_article: (String, i64) = upgraded.query_row(
        "SELECT body,f.saved_ms FROM articles a JOIN favorites f ON f.article_id=a.article_id WHERE a.article_id='1'",
        [], |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    assert_eq!(saved_article, ("旧正文".into(), 7_000));
    let old_sync: (i64, i64, String) = upgraded.query_row(
        "SELECT through_ms,last_attempt_ms,last_error FROM account_sync WHERE account_id=1 AND content_type='article'",
        [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    assert_eq!(old_sync, (5_000, 6_000, "旧长文错误".into()));
    let old_run: (String, i64) = upgraded.query_row(
        "SELECT state,ended_ms FROM batch_runs WHERE id=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    assert_eq!(old_run, ("finished".into(), 6_000));
    assert_eq!(
        crate::repositories::short_post::history(dir, false)?.len(),
        1
    );
    Ok(())
}

#[test]
fn v8_migration_failure_rolls_back_to_v7_and_retries_cleanly() -> DbResult<()> {
    let tmp = tempdir()?;
    let dir = tmp.path();
    let db = seed(dir, 7)?;
    db.execute_batch(
        "INSERT INTO articles VALUES
         ('1','https://x.com/alice/status/1','@alice','Alice','标题','正文',NULL,'full',100,'2026-12-01T00:00:00Z','/root','Alice/1');",
    )?;
    let mut broken = MIGRATIONS.to_vec();
    broken[7].1 = "BEGIN IMMEDIATE; CREATE TABLE article_versions(version_id INTEGER PRIMARY KEY); PRAGMA user_version=8; SELECT * FROM missing_table; COMMIT;";
    let error = prepare(dir, &db, &broken).unwrap_err().to_string();
    assert!(
        error.contains("008_article_versions.sql")
            && error.contains("当前 V7")
            && error.contains("library-v7-")
    );
    assert_eq!(version(&db)?, 7);
    assert!(db.prepare("SELECT * FROM article_versions").is_err());
    drop(db);
    drop(startup(dir)?);
    let fixed = connect(dir)?;
    assert_eq!(version(&fixed)?, target());
    assert_eq!(
        fixed.query_row("SELECT count(*) FROM article_versions", [], |r| r
            .get::<_, i64>(0))?,
        1
    );
    Ok(())
}

#[test]
fn v11_short_post_tasks_keep_scheduled_history_and_allow_manual_tasks_in_same_slot() -> DbResult<()>
{
    use crate::models::short_post::TaskTrigger;
    use crate::repositories::short_post::{self, TaskSource};

    let dir = tempdir()?;
    let data = dir.path();
    let old = seed(data, 11)?;
    old.execute_batch(
        "INSERT INTO followed_accounts(id,platform,handle,handle_key,display_name,profile_url,is_following,collection_enabled)
         VALUES (1,'x','Alice','alice','Alice','https://x.com/Alice',1,1);
         INSERT INTO account_sync VALUES (1,'post',100,200,210,NULL);
         INSERT INTO short_post_tasks VALUES (12,100,200,210,220,'success',NULL);
         INSERT INTO short_post_task_authors VALUES (12,1,'Alice',100,'success',1,NULL);
         INSERT INTO short_posts(post_id,payload) VALUES ('301','{}');
         INSERT INTO short_post_sources VALUES ('301',1,NULL);
         INSERT INTO short_post_metrics VALUES (12,1,'301',215,'{}');",
    )?;
    drop(old);
    drop(startup(data)?);
    drop(startup(data)?);
    let db = connect(data)?;
    assert_eq!(version(&db)?, target());
    assert_eq!(snapshots(data)?.len(), 1);
    assert_eq!(db.query_row("SELECT observed_ms FROM short_post_metrics WHERE task_id=12 AND account_id=1 AND post_id='301'", [], |r| r.get::<_, i64>(0))?, 215);
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM short_post_sources WHERE post_id='301'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        1
    );
    assert_eq!(
        db.query_row(
            "SELECT through_ms FROM account_sync WHERE account_id=1 AND content_type='post'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        200
    );
    assert!(db
        .execute(
            "INSERT INTO short_post_metrics VALUES (12,2,'301',215,'{}')",
            []
        )
        .is_err());
    let task = short_post::history(data, false)?.pop().unwrap();
    assert_eq!(
        (task.id, task.trigger, task.added, task.ended_ms),
        (12, TaskTrigger::Scheduled, 1, Some(220))
    );
    assert_eq!(short_post::details(data, task.id)?[0].from_ms, 100);
    let prepare = |source| short_post::prepare(data, 100, 200, 225, source);
    assert!(prepare(TaskSource::Scheduled {
        account_ids: &[1],
        batch_size: 1.try_into()?,
    })?
    .is_none());
    let handles = ["Alice".to_owned()];
    assert!(prepare(TaskSource::ManualAuthors(&handles))?.is_some());
    assert!(prepare(TaskSource::ManualLink {
        handle: "Alice",
        post_id: "301"
    })?
    .is_some());
    let tasks = short_post::history(data, false)?;
    assert_eq!(
        (tasks[0].trigger, tasks[0].post_id.as_deref()),
        (TaskTrigger::Manual, Some("301"))
    );
    assert_eq!(
        (tasks[1].trigger, tasks[1].post_id.as_deref()),
        (TaskTrigger::Manual, None)
    );
    assert_eq!(tasks.iter().map(|t| t.to_ms).collect::<Vec<_>>(), [200; 3]);
    integrity(&db)?;
    Ok(())
}

#[test]
fn v13_youtube_profile_migration_keeps_favorites_and_follows() -> DbResult<()> {
    use crate::repositories::{account::Accounts, youtube::Youtube};
    let tmp = tempdir()?;
    let data = tmp.path();
    seed(data, 13)?.execute_batch(
        "INSERT INTO followed_accounts(id,platform,handle,handle_key,display_name,profile_url,is_following,collection_enabled,platform_user_id)
         VALUES (1,'youtube','same','same','旧昵称','https://www.youtube.com/@same',1,0,'channel');
         INSERT INTO youtube_videos(video_id,channel_id,channel_name,title,published_date,source_url,transcript,segments,favorite_ms)
         VALUES ('v','channel','旧名称','视频','2026-12-12','source','正文','[]',100);",
    )?;
    drop(startup(data)?);
    let accounts = Accounts::open(data)?;
    assert!(accounts.youtube_avatars()?.is_empty());
    assert_eq!(
        Youtube::open(data)?.list(&Default::default())?[0]
            .video
            .channel_name,
        "旧名称"
    );
    accounts.save_youtube_profile(1, "channel", "新名称", Some("data:image/png;base64,AA=="))?;
    drop(accounts);
    drop(startup(data)?);
    assert_eq!(snapshots(data)?.len(), 1);
    assert_eq!(Accounts::open(data)?.get(1)?.name, "旧昵称");
    assert_eq!(Accounts::open(data)?.youtube_avatars()?.len(), 1);
    let detail = Youtube::open(data)?.detail("v")?.unwrap();
    assert!(detail.summary.favorite);
    assert_eq!(detail.summary.video.channel_name, "新名称");
    assert_eq!(detail.transcript.text, "正文");
    Ok(())
}

#[test]
fn v12_youtube_migration_adds_empty_archive_and_preserves_prior_platform_data() -> DbResult<()> {
    use crate::models::youtube::TaskStatus;
    use crate::repositories::{account::Accounts, youtube::Youtube};

    let tmp = tempdir()?;
    let data = tmp.path();
    let old = seed(data, 12)?;
    old.execute_batch(
        "INSERT INTO followed_accounts(id,platform,handle,handle_key,display_name,profile_url,is_following,collection_enabled)
         VALUES (1,'x','same','same','X','https://x.com/same',1,1),
                (2,'youtube','same','same','频道','https://www.youtube.com/@same',1,0);
         INSERT INTO account_sync VALUES (1,'article',100,200,210,'旧长文错误'),(1,'post',150,220,230,NULL);
         INSERT INTO articles(article_id,source_url,author_handle,author_name,title,body,content_state,archive_root,relative_dir)
         VALUES ('1','https://x.com/same/status/1','@same','X','旧标题','旧正文','full','/root','example/1');
         INSERT INTO favorites VALUES ('1',220);
         INSERT INTO manual_tasks VALUES (1,230,'article','@same','1','partial','旧记录','旧错误');
         INSERT INTO short_post_tasks(id,from_ms,to_ms,started_ms,ended_ms,status)
         VALUES (1,150,220,225,235,'success');
         INSERT INTO short_post_task_authors VALUES (1,1,'same',150,'success',1,NULL);
         INSERT INTO short_posts(post_id,payload) VALUES ('1','{}');
         INSERT INTO short_post_sources VALUES ('1',1,NULL);",
    )?;
    drop(old);
    drop(startup(data)?);
    drop(startup(data)?);
    assert_eq!(snapshots(data)?.len(), 1);
    let db = connect(data)?;
    assert_eq!(version(&db)?, target());
    assert!(Youtube::open(data)?.history()?.is_empty());
    assert!(Youtube::open(data)?.list(&Default::default())?.is_empty());
    assert_eq!(Youtube::open(data)?.favorite_count()?, 0);
    db.execute(
        "INSERT INTO youtube_tasks (kind,trigger,started_ms,ended_ms,status)
         VALUES ('channels','manual',300,301,'skipped')",
        [],
    )?;
    let skipped = Youtube::open(data)?.history()?.remove(0);
    assert_eq!(skipped.status, TaskStatus::Skipped);
    assert_eq!(skipped.unresolved, 0);
    assert_eq!(
        db.query_row(
            "SELECT payload,favorite_ms FROM short_posts WHERE post_id='1'",
            [],
            |r| { Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?)) }
        )?,
        ("{}".into(), None)
    );
    assert!(Accounts::open(data)?
        .youtube_scheduled(i64::MAX)?
        .is_empty());
    assert_eq!(Accounts::open(data)?.get(2)?.name, "频道");
    assert_eq!(
        db.query_row("SELECT body,saved_ms FROM articles a JOIN favorites f ON f.article_id=a.article_id WHERE a.article_id='1'", [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?,
        ("旧正文".into(), 220)
    );
    assert_eq!(
        db.query_row("SELECT through_ms,last_error FROM account_sync WHERE account_id=1 AND content_type='article'", [], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?,
        (200, "旧长文错误".into())
    );
    assert_eq!(
        db.query_row("SELECT through_ms,added FROM account_sync JOIN short_post_task_authors USING(account_id) WHERE content_type='post'", [], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?,
        (220, 1)
    );
    assert_eq!(
        db.query_row("SELECT message FROM manual_tasks WHERE id=1", [], |r| {
            r.get::<_, String>(0)
        })?,
        "旧错误"
    );
    Ok(())
}
