use crate::{
    db,
    models::{
        batch::{Attempt, MediaStatus, PriorError, Record, Round},
        ImportResult,
    },
};
use rusqlite::params;
pub mod media;
pub mod operations;
use std::{
    fs::{self, File, TryLockError},
    path::Path,
};

// A process crash releases the lease. No SQLite transaction spans a browser operation.
pub fn lease(data: &Path) -> ImportResult<Option<File>> {
    fs::create_dir_all(data)?;
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(data.join("batch.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

pub fn interrupt_open(data: &Path) -> ImportResult<()> {
    db::open(data)?.execute(
        "UPDATE batch_runs SET state='interrupted' WHERE state='running'",
        [],
    )?;
    Ok(())
}

pub fn begin(data: &Path, round: &Round) -> ImportResult<i64> {
    let db = db::open(data)?;
    db.execute(
        "INSERT INTO batch_runs(snapshot,state) VALUES(?1,'running')",
        [serde_json::to_string(round)?],
    )?;
    Ok(db.last_insert_rowid())
}

pub fn append(
    data: &Path,
    id: i64,
    round: &Round,
    attempt: &Attempt,
    shots: &[String],
) -> ImportResult<()> {
    let mut db = db::open(data)?;
    let tx = db.transaction()?;
    tx.execute(
        "INSERT INTO batch_attempts(run_id,sequence,detail,screenshots) VALUES(?1,?2,?3,?4)",
        params![
            id,
            i64::try_from(attempt.sequence)?,
            serde_json::to_string(attempt)?,
            serde_json::to_string(shots)?
        ],
    )?;
    if let Some(report) = &attempt.report {
        media::link(&tx, id, attempt.sequence, &report.missing_media)?;
    }
    if tx.execute(
        "UPDATE batch_runs SET snapshot=?1 WHERE id=?2 AND state='running'",
        params![serde_json::to_string(round)?, id],
    )? != 1
    {
        return Err("任务记录已关闭".into());
    }
    tx.commit()?;
    Ok(())
}

pub fn finish(data: &Path, id: i64, state: &str, ended: i64) -> ImportResult<()> {
    db::open(data)?.execute(
        "UPDATE batch_runs SET state=?1,ended_ms=?2 WHERE id=?3 AND state='running'",
        params![state, ended, id],
    )?;
    Ok(())
}

pub fn records(data: &Path) -> ImportResult<Vec<Record>> {
    let db = db::open(data)?;
    let mut stmt = db.prepare(
        "SELECT id,snapshot,state,ended_ms,media_plan,media_saved,
        COALESCE(sum(m.remaining),0),
        EXISTS(SELECT 1 FROM batch_attempts WHERE run_id=r.id AND media_indexed=0),review_plan,
        count(m.article_id)
        FROM batch_runs r LEFT JOIN batch_media m ON m.run_id=r.id AND m.remaining>0
        GROUP BY r.id ORDER BY r.id DESC",
    )?;
    let mut rows = stmt.query([])?;
    let mut result = vec![];
    while let Some(row) = rows.next()? {
        result.push(Record {
            id: row.get(0)?,
            round: serde_json::from_str(&row.get::<_, String>(1)?)?,
            state: serde_json::from_value(serde_json::Value::String(row.get(2)?))?,
            ended: row.get(3)?,
            unresolved: vec![],
            review: super::metrics::summary(&db, row.get(0)?, row.get(8)?)?,
            media: MediaStatus {
                planned: row.get(4)?,
                saved: row.get(5)?,
                remaining: row.get(6)?,
                articles: row.get(9)?,
                unverified: row.get(7)?,
            },
        });
    }
    Ok(result)
}

type AuthorCheckpoint = (String, Option<i64>, Option<PriorError>);

pub fn checkpoints(data: &Path) -> ImportResult<Vec<AuthorCheckpoint>> {
    let db = db::open(data)?;
    let mut stmt = db.prepare("SELECT a.handle,s.through_ms,p.attempted_ms,p.message FROM account_sync s JOIN followed_accounts a ON a.id=s.account_id LEFT JOIN prior_sync_errors p ON p.account_id=a.id WHERE a.platform='x' AND s.content_type='article'")?;
    let mut result = vec![];
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let handle: String = row.get(0)?;
        let prior = match row.get(2)? {
            Some(at) => Some(PriorError {
                handle: handle.clone(),
                at,
                message: row.get(3)?,
            }),
            None => None,
        };
        result.push((handle, row.get(1)?, prior));
    }
    Ok(result)
}

pub fn attempts(data: &Path, id: i64) -> ImportResult<Vec<Attempt>> {
    let db = db::open(data)?;
    let mut stmt = db.prepare(
        "SELECT a.detail,a.media_indexed,count(m.article_id),COALESCE(sum(m.remaining),0)
         FROM batch_attempts a LEFT JOIN batch_media m
           ON m.run_id=a.run_id AND m.sequence=a.sequence AND m.remaining>0
         WHERE a.run_id=?1 GROUP BY a.sequence ORDER BY a.sequence",
    )?;
    let mut rows = stmt.query([id])?;
    let mut result = vec![];
    while let Some(row) = rows.next()? {
        let mut attempt: Attempt = serde_json::from_str(&row.get::<_, String>(0)?)?;
        if row.get::<_, bool>(1)? {
            if let Some(report) = &mut attempt.report {
                report.partial = usize::try_from(row.get::<_, i64>(2)?)?;
                report.missing_items = Some(usize::try_from(row.get::<_, i64>(3)?)?);
            }
        }
        result.push(attempt);
    }
    Ok(result)
}

pub fn screenshot_name(
    data: &Path,
    id: i64,
    sequence: usize,
    index: usize,
) -> ImportResult<String> {
    let names: String = db::open(data)?.query_row(
        "SELECT screenshots FROM batch_attempts WHERE run_id=?1 AND sequence=?2",
        params![id, i64::try_from(sequence)?],
        |r| r.get(0),
    )?;
    let names: Vec<String> = serde_json::from_str(&names)?;
    names
        .into_iter()
        .nth(index)
        .ok_or_else(|| "没有这张截图".into())
}
