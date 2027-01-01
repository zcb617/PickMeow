use super::{
    connect, integrity, seed, snapshots, startup, target, tempdir, version, Connection, DbResult,
    MIGRATIONS,
};
use rusqlite::types::Value;

type Rows = Vec<Vec<Value>>;
fn rows(db: &Connection, query: &str) -> DbResult<Rows> {
    let mut stmt = db.prepare(query)?;
    let count = stmt.column_count();
    let data = stmt.query_map([], |row| {
        (0..count)
            .map(|i| row.get(i))
            .collect::<rusqlite::Result<Vec<Value>>>()
    })?;
    Ok(data.collect::<rusqlite::Result<_>>()?)
}

#[test]
fn v17_to_v18_bilibili_preserves_every_existing_column_row_index_and_reference() -> DbResult<()> {
    let dir = tempdir()?;
    let data = dir.path();
    let db = seed(data, 17)?;
    crate::repositories::archive::external::seed_archive(&db)?;
    db.execute_batch(
        "INSERT INTO followed_accounts(id,platform,platform_user_id,handle,handle_key,display_name,profile_url,avatar_url,notes,is_following,collection_enabled,created_ms,updated_ms,youtube_enabled_ms)
         VALUES(101,'youtube','UCone','same','same','频道','https://www.youtube.com/@same','avatar','备注',1,1,12,34,56),
               (102,'youtube','UCtwo','paused','paused','暂停频道','https://www.youtube.com/@paused',NULL,'',1,0,22,44,NULL);
         INSERT INTO youtube_channel_sync VALUES(101,'2026-10-01','2026-12-30',78,'旧错误'),(102,'2026-10-02',NULL,79,NULL);
         INSERT INTO youtube_channel_profiles VALUES('UCone','原名称','data:image/png;base64,AA==');
         INSERT INTO youtube_videos(video_id,channel_id,channel_handle_key,channel_name,title,published_date,source_url,transcript,segments,favorite_ms)
         VALUES('video','UCone','same','频道','旧标题','2026-12-30','https://www.youtube.com/watch?v=video','原文不变','[]',99);
         INSERT INTO youtube_metrics(video_id,observed_ms,planned_ms,observed_date,views,likes,comments) VALUES('video',100,90,'2026-12-30',0,NULL,3);
         INSERT INTO youtube_tasks(id,kind,trigger,planned_ms,started_ms,ended_ms,status,error) VALUES(101,'channels','scheduled',90,91,92,'failed','任务错误');
         INSERT INTO youtube_attempts(task_id,sequence,stage,account_id,channel_id,target_name,from_date,to_date,automatic_retry,status,added,complete_scan,failures,reason,restrictions)
         VALUES(101,1,'channel',101,'UCone','频道','2026-10-01','2026-12-30',0,'failed',1,0,'[]','旧原因','[]');
         INSERT INTO short_posts(post_id,payload,favorite_ms) VALUES('700','{}',123);
         INSERT INTO short_post_tasks(id,from_ms,to_ms,started_ms,ended_ms,status) VALUES(101,1,2,3,4,'success');
         INSERT INTO short_post_task_authors VALUES(101,101,'same',1,'success',1,NULL);
         INSERT INTO short_post_sources VALUES('700',101,NULL);
         INSERT INTO x_reply_scans(root_id,last_attempt_ms,platform_count,finished) VALUES('700',123,1,1);
         INSERT INTO x_replies VALUES('700','701','700','{}');"
    )?;
    let tables=db.prepare("SELECT name FROM sqlite_schema WHERE type='table' AND name NOT GLOB 'sqlite_*' ORDER BY name")?.query_map([],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut before = Vec::new();
    for table in tables {
        let names = db
            .prepare(&format!("SELECT * FROM {table} LIMIT 0"))?
            .column_names()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let query = format!("SELECT {} FROM {table} ORDER BY rowid", names.join(","));
        before.push((query.clone(), rows(&db, &query)?));
    }
    drop(db);
    for _ in 0..2 {
        drop(startup(data)?);
        let db = connect(data)?;
        assert_eq!(version(&db)?, target());
        for (query, expected) in &before {
            assert_eq!(&rows(&db, query)?, expected, "{query}");
        }
        assert!(!db.prepare("PRAGMA foreign_key_check")?.exists([])?);
        assert_eq!(
            db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))?,
            "ok"
        );
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM followed_accounts WHERE bilibili_enabled_ms IS NOT NULL",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            0
        );
    }
    assert_eq!(snapshots(data)?.len(), 1);
    let db = connect(data)?;
    assert!(db
        .execute(
            "UPDATE followed_accounts SET youtube_enabled_ms=1 WHERE platform='x'",
            []
        )
        .is_err());
    assert!(db
        .execute(
            "UPDATE followed_accounts SET bilibili_enabled_ms=1 WHERE platform='youtube'",
            []
        )
        .is_err());
    db.execute("INSERT INTO followed_accounts(platform,platform_user_id,handle,handle_key,display_name,profile_url,is_following,collection_enabled,bilibili_enabled_ms) VALUES('bilibili','123','123','123','UP','url',1,1,100)",[])?;
    assert!(db
        .execute(
            "UPDATE followed_accounts SET collection_enabled=0 WHERE platform='bilibili'",
            []
        )
        .is_err());
    integrity(&db)?;
    Ok(())
}

#[test]
fn v18_bilibili_failure_rolls_back_parent_rebuild_cascade_copy_and_version() -> DbResult<()> {
    let dir = tempdir()?;
    let db = seed(dir.path(), 17)?;
    db.execute_batch("INSERT INTO followed_accounts(id,platform,handle,handle_key,display_name,profile_url,is_following,collection_enabled) VALUES(1,'youtube','name','name','名称','url',1,0);
        INSERT INTO youtube_channel_sync VALUES(1,'2026-10-01','2026-12-30',100,'旧错误');")?;
    let mut sql = MIGRATIONS[17].1.to_owned();
    sql = sql.replace(
        "PRAGMA user_version = 18;",
        "INSERT INTO missing_migration_table VALUES(1); PRAGMA user_version = 18;",
    );
    assert!(db.execute_batch(&sql).is_err());
    db.execute_batch("ROLLBACK")?;
    assert_eq!(version(&db)?, 17);
    assert_eq!(
        db.query_row(
            "SELECT last_error FROM youtube_channel_sync WHERE account_id=1",
            [],
            |r| r.get::<_, String>(0)
        )?,
        "旧错误"
    );
    assert!(!db
        .prepare("SELECT name FROM sqlite_schema WHERE name='bilibili_videos'")?
        .exists([])?);
    db.execute_batch(MIGRATIONS[17].1)?;
    assert_eq!(version(&db)?, 18);
    integrity(&db)?;
    Ok(())
}

#[test]
fn v18_bilibili_foreign_key_guard_aborts_before_commit_on_invalid_reference() -> DbResult<()> {
    let dir = tempdir()?;
    let db = seed(dir.path(), 17)?;
    db.execute_batch("PRAGMA foreign_keys=OFF; INSERT INTO account_sync(account_id,content_type,initial_from_ms) VALUES(999,'article',0); PRAGMA foreign_keys=ON;")?;
    assert!(db.execute_batch(MIGRATIONS[17].1).is_err());
    db.execute_batch("ROLLBACK")?;
    assert_eq!(version(&db)?, 17);
    assert!(!db
        .prepare("SELECT name FROM sqlite_schema WHERE name='bilibili_videos'")?
        .exists([])?);
    Ok(())
}
