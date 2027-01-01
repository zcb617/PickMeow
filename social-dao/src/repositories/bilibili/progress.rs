use super::{read_date, Bilibili};
use crate::models::{bilibili::ChannelSync, ImportResult};
use chrono::NaiveDate;
use rusqlite::{params, Connection, OptionalExtension};

impl Bilibili {
    pub fn channel_sync(&self, account_id: i64) -> ImportResult<Option<ChannelSync>> {
        Ok(self.0.query_row(
            "SELECT account_id,initial_from_date,through_date,last_attempt_ms,last_error FROM bilibili_channel_sync WHERE account_id=?1",
            [account_id], |r| Ok(ChannelSync {
                account_id:r.get(0)?, initial_from_date:read_date(r,1)?.ok_or(rusqlite::Error::InvalidQuery)?,
                through_date:read_date(r,2)?,last_attempt_ms:r.get(3)?,last_error:r.get(4)?,
            }),
        ).optional()?)
    }

    /// Persists the first tracked window start before external work, even if it fails.
    pub fn anchor_channel(
        &self,
        account_id: i64,
        initial_from_date: NaiveDate,
        now_ms: i64,
    ) -> ImportResult<NaiveDate> {
        self.0
            .query_row(
                "INSERT INTO bilibili_channel_sync(account_id,initial_from_date,last_attempt_ms)
             SELECT id,?2,?3 FROM followed_accounts WHERE id=?1 AND platform='bilibili'
             ON CONFLICT(account_id) DO UPDATE SET last_attempt_ms=excluded.last_attempt_ms
             RETURNING coalesce(through_date,initial_from_date)",
                params![account_id, initial_from_date.to_string(), now_ms],
                |r| read_date(r, 0),
            )?
            .ok_or_else(|| "缺少 B 站 频道采集起始日期".into())
    }

    pub fn finish_channel(
        &self,
        account_id: i64,
        through_date: Option<NaiveDate>,
        error: Option<&str>,
    ) -> ImportResult<()> {
        update_channel_progress(&self.0, account_id, through_date, error)
    }
}

pub(super) fn update_channel_progress(
    db: &Connection,
    account_id: i64,
    through_date: Option<NaiveDate>,
    error: Option<&str>,
) -> ImportResult<()> {
    let changed = db.execute(
        "UPDATE bilibili_channel_sync SET last_error=?3,through_date=CASE
             WHEN ?2 IS NOT NULL AND (through_date IS NULL OR through_date<?2) THEN ?2 ELSE through_date END
         WHERE account_id=?1
           AND EXISTS(SELECT 1 FROM followed_accounts WHERE id=?1 AND platform='bilibili')",
        params![account_id, through_date.map(|date| date.to_string()), error],
    )?;
    if changed == 0 {
        return Err("未找到频道的采集进度".into());
    }
    Ok(())
}
