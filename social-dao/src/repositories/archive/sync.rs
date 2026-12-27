use crate::{db, models::ImportResult};
use rusqlite::params;
use std::path::Path;

pub fn anchor(data: &Path, account_id: i64, initial: i64, now: i64) -> ImportResult<i64> {
    let db = db::open(data)?;
    Ok(db.query_row(
        "INSERT INTO account_sync(account_id,content_type,initial_from_ms,last_attempt_ms)
         VALUES (?1,'article',?2,?3) ON CONFLICT(account_id,content_type)
         DO UPDATE SET last_attempt_ms=excluded.last_attempt_ms
         RETURNING COALESCE(through_ms,initial_from_ms)",
        params![account_id, initial, now],
        |r| r.get(0),
    )?)
}

pub fn finish(
    data: &Path,
    account_id: i64,
    to: Option<i64>,
    error: Option<&str>,
) -> ImportResult<()> {
    let db = db::open(data)?;
    db.execute(
        "UPDATE account_sync SET last_error=?3,through_ms=CASE
         WHEN through_ms IS NULL OR through_ms<?1 THEN ?1 ELSE through_ms END
         WHERE account_id=?2 AND content_type='article'",
        params![to, account_id, error],
    )?;
    Ok(())
}
