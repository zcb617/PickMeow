mod external;
pub use external::{read_external, ExternalPost};
mod library;
mod media;
pub use library::{list_posts, read_post, set_favorite};
pub use media::AuthorMedia;

use crate::{
    db,
    models::{
        account::Platform,
        batch::TaskStatus,
        short_post::{AuthorRecord, ShortPost, Task, TaskTrigger},
        ImportResult,
    },
};
use rusqlite::{params, OptionalExtension, Transaction, TransactionBehavior};
use std::{
    fs::{self, File, TryLockError},
    num::NonZeroU32,
    path::Path,
};

pub struct Target {
    pub account_id: i64,
    pub handle: String,
    pub from_ms: i64,
}

pub struct Lease {
    _file: File,
}

pub fn lease(data: &Path) -> ImportResult<Option<Lease>> {
    fs::create_dir_all(data)?;
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(data.join("short-post.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(Lease { _file: file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

pub enum TaskSource<'a> {
    Scheduled {
        account_ids: &'a [i64],
        batch_size: NonZeroU32,
    },
    ManualAuthors(&'a [String]),
    ManualLink {
        handle: &'a str,
        post_id: &'a str,
    },
}

fn scheduled_targets(
    tx: &Transaction<'_>,
    account_ids: &[i64],
    batch_size: NonZeroU32,
    from_ms: i64,
) -> ImportResult<Vec<Target>> {
    let ids = serde_json::to_string(account_ids)?;
    // Save the original window for every eligible author, not just this batch.
    tx.execute(
        "INSERT INTO account_sync(account_id,content_type,initial_from_ms)
         SELECT value,'post',?2 FROM json_each(?1) WHERE true
         ON CONFLICT(account_id,content_type) DO NOTHING",
        params![ids, from_ms],
    )?;
    let mut stmt = tx.prepare(
        "SELECT a.id,a.handle,COALESCE(s.through_ms,s.initial_from_ms)
         FROM followed_accounts a JOIN account_sync s ON s.account_id=a.id AND s.content_type='post'
         WHERE a.id IN (SELECT value FROM json_each(?1))
         ORDER BY s.last_attempt_ms ASC,a.id ASC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![ids, batch_size.get()], |row| {
        Ok(Target {
            account_id: row.get(0)?,
            handle: row.get(1)?,
            from_ms: row.get(2)?,
        })
    })?;
    let mut targets = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    for target in &mut targets {
        // Retain the existing recovery behavior for an older scheduled window.
        if tx.execute(
            "UPDATE account_sync SET initial_from_ms=?2,through_ms=NULL
             WHERE account_id=?1 AND content_type='post' AND initial_from_ms>?2",
            params![target.account_id, from_ms],
        )? != 0
        {
            target.from_ms = from_ms;
        }
    }
    Ok(targets)
}

fn manual_target(tx: &Transaction<'_>, handle: &str, from_ms: i64) -> ImportResult<Target> {
    let account_id = tx.query_row(
        "SELECT id FROM followed_accounts WHERE platform=?1 AND handle_key=?2",
        params![Platform::X.key(), handle.to_lowercase()],
        |row| row.get(0),
    )?;
    Ok(Target {
        account_id,
        handle: handle.to_owned(),
        from_ms,
    })
}

pub fn prepare(
    data: &Path,
    from_ms: i64,
    to_ms: i64,
    started_ms: i64,
    source: TaskSource<'_>,
) -> ImportResult<Option<(i64, Vec<Target>)>> {
    let mut db = db::open(data)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (trigger, post_id) = match source {
        TaskSource::Scheduled { .. } => ("scheduled", None),
        TaskSource::ManualAuthors(_) => ("manual", None),
        TaskSource::ManualLink { post_id, .. } => ("manual", Some(post_id)),
    };
    let Some(id) = tx
        .query_row(
            "INSERT INTO short_post_tasks(from_ms,to_ms,started_ms,status,trigger,post_id)
             VALUES(?1,?2,?3,'running',?4,?5)
             ON CONFLICT(to_ms) WHERE trigger='scheduled' DO NOTHING RETURNING id",
            params![from_ms, to_ms, started_ms, trigger, post_id],
            |r| r.get(0),
        )
        .optional()?
    else {
        return Ok(None);
    };
    let targets = match source {
        TaskSource::Scheduled {
            account_ids,
            batch_size,
        } => scheduled_targets(&tx, account_ids, batch_size, from_ms)?,
        TaskSource::ManualAuthors(handles) => handles
            .iter()
            .map(|handle| manual_target(&tx, handle, from_ms))
            .collect::<ImportResult<Vec<_>>>()?,
        TaskSource::ManualLink { handle, .. } => vec![manual_target(&tx, handle, from_ms)?],
    };
    for target in &targets {
        tx.execute(
            "INSERT INTO short_post_task_authors(task_id,account_id,handle,from_ms)
             VALUES(?1,?2,?3,?4)",
            params![id, target.account_id, target.handle, target.from_ms],
        )?;
    }
    tx.commit()?;
    Ok(Some((id, targets)))
}

pub fn begin_author(data: &Path, id: i64, account_id: i64) -> ImportResult<()> {
    let changed = db::open(data)?.execute(
        "UPDATE short_post_task_authors SET status='running'
         WHERE task_id=?1 AND account_id=?2 AND status IS NULL
           AND EXISTS (SELECT 1 FROM short_post_tasks WHERE id=?1 AND status='running')",
        params![id, account_id],
    )?;
    if changed != 1 {
        return Err("短文作者任务已关闭".into());
    }
    Ok(())
}

fn save_posts(
    tx: &Transaction<'_>,
    id: i64,
    account_id: i64,
    observed_ms: i64,
    posts: Vec<ShortPost>,
    media: &AuthorMedia<'_>,
) -> ImportResult<u32> {
    let mut insert = tx.prepare(
        "INSERT INTO short_posts(post_id,payload) VALUES(?1,?2)
         ON CONFLICT(post_id) DO NOTHING",
    )?;
    let mut refresh = tx.prepare("UPDATE short_posts SET payload=?2 WHERE post_id=?1")?;
    let mut source = tx.prepare(
        "INSERT INTO short_post_sources(post_id,account_id,reposted_by_json) VALUES(?1,?2,?3)
         ON CONFLICT(post_id,account_id) DO UPDATE SET
         reposted_by_json=COALESCE(excluded.reposted_by_json,short_post_sources.reposted_by_json)",
    )?;
    let mut metrics = tx.prepare(
        "INSERT INTO short_post_metrics(task_id,account_id,post_id,observed_ms,metrics_json)
         VALUES(?1,?2,?3,?4,?5) ON CONFLICT(task_id,account_id,post_id) DO NOTHING",
    )?;
    let mut added = 0_usize;
    for mut post in posts {
        // The same original post can be seen via several different reposters.
        let reposter = post
            .reposted_by
            .take()
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let mut local = library::payload(tx, &post.id)?
            .as_deref()
            .map(media::LocalMedia::from_payload)
            .unwrap_or_default()
            .local_media;
        if let Some(added) = media.added(&post.id) {
            local.extend(added.clone());
        }
        let mut payload = serde_json::to_value(&post)?;
        if !local.is_empty() {
            payload["local_media"] = serde_json::to_value(local)?;
        }
        let payload = serde_json::to_string(&payload)?;
        if insert.execute(params![post.id, payload])? == 0 {
            refresh.execute(params![post.id, payload])?;
        } else {
            added += 1;
        }
        source.execute(params![post.id, account_id, reposter])?;
        metrics.execute(params![
            id,
            account_id,
            post.id,
            observed_ms,
            serde_json::to_string(&post.metrics)?
        ])?;
    }
    Ok(u32::try_from(added)?)
}

pub struct AuthorOutcome<'a> {
    pub posts: Vec<ShortPost>,
    pub media: AuthorMedia<'a>,
    pub fetch_error: Option<&'a str>,
    pub detail_error: Option<&'a str>,
}

pub fn finish_author(
    data: &Path,
    id: i64,
    account_id: i64,
    observed_ms: i64,
    outcome: AuthorOutcome<'_>,
) -> ImportResult<()> {
    let mut db = db::open(data)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let added = if outcome.posts.is_empty() {
        0
    } else {
        save_posts(
            &tx,
            id,
            account_id,
            observed_ms,
            outcome.posts,
            &outcome.media,
        )?
    };
    let status = if outcome.fetch_error.is_some() {
        "failed"
    } else {
        "success"
    };
    let (to_ms, is_scheduled) = tx.query_row(
        "UPDATE short_post_task_authors SET status=?3,added=?4,error=?5
         WHERE task_id=?1 AND account_id=?2 AND status='running'
           AND EXISTS (SELECT 1 FROM short_post_tasks WHERE id=?1 AND status='running')
         RETURNING (SELECT to_ms FROM short_post_tasks WHERE id=?1),
                   (SELECT trigger='scheduled' FROM short_post_tasks WHERE id=?1)",
        params![id, account_id, status, added, outcome.detail_error],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?)),
    )?;
    if is_scheduled {
        tx.execute(
            "UPDATE account_sync SET last_attempt_ms=?2,last_error=?3,
                    through_ms=CASE WHEN ?3 IS NULL THEN ?4 ELSE through_ms END
             WHERE account_id=?1 AND content_type='post'
               AND ?4 >= COALESCE(through_ms,initial_from_ms)",
            params![account_id, observed_ms, outcome.fetch_error, to_ms],
        )?;
    }
    tx.commit()?;
    outcome.media.commit();
    Ok(())
}

pub fn finish(
    data: &Path,
    id: i64,
    status: TaskStatus,
    ended_ms: i64,
    error: Option<&str>,
) -> ImportResult<()> {
    let status = match status {
        TaskStatus::Success => "success",
        TaskStatus::Partial => "partial",
        TaskStatus::Failed => "failed",
        _ => return Err("无效的短文任务结束状态".into()),
    };
    let mut db = db::open(data)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "UPDATE short_post_task_authors SET status='interrupted',error=?2
         WHERE task_id=?1 AND status='running'",
        params![id, error],
    )?;
    let changed = tx.execute(
        "UPDATE short_post_tasks SET status=?2,ended_ms=?3,error=?4 WHERE id=?1 AND status='running'",
        params![id, status, ended_ms, error],
    )?;
    if changed != 1 {
        return Err("短文任务已关闭".into());
    }
    tx.commit()?;
    Ok(())
}

pub fn interrupt_open(data: &Path, ended_ms: i64, error: &str) -> ImportResult<()> {
    let mut db = db::open(data)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "UPDATE short_post_task_authors SET status='interrupted',error=?1
         WHERE task_id IN (SELECT id FROM short_post_tasks WHERE status='running') AND status='running'",
        [error],
    )?;
    tx.execute(
        "UPDATE short_post_tasks SET status='interrupted',ended_ms=?1,error=?2 WHERE status='running'",
        params![ended_ms, error],
    )?;
    tx.commit()?;
    if let Err(error) = media::recover(data, &db) {
        eprintln!("[短文] 未能清理中断的媒体归档：{error}");
    }
    Ok(())
}

fn read_status(value: &str) -> rusqlite::Result<TaskStatus> {
    Ok(match value {
        "running" => TaskStatus::Running,
        "success" => TaskStatus::Success,
        "partial" => TaskStatus::Partial,
        "failed" => TaskStatus::Failed,
        "interrupted" => TaskStatus::Interrupted,
        _ => return Err(rusqlite::Error::InvalidQuery),
    })
}

pub fn history(data: &Path, latest_only: bool) -> ImportResult<Vec<Task>> {
    let db = db::open(data)?;
    let mut stmt = db.prepare(
        "WITH recent AS (
             SELECT * FROM short_post_tasks ORDER BY id DESC LIMIT ?1
         )
         SELECT t.id,t.from_ms,t.to_ms,t.started_ms,t.ended_ms,t.status,t.error,
                max(a.handle) FILTER (WHERE a.status='running'),count(a.account_id),
                count(*) FILTER (WHERE a.status='success'),count(*) FILTER (WHERE a.status='failed'),
                COALESCE(sum(a.added),0),t.trigger,t.post_id
         FROM recent t LEFT JOIN short_post_task_authors a ON a.task_id=t.id
         GROUP BY t.id ORDER BY t.id DESC",
    )?;
    let rows = stmt.query_map([if latest_only { 1 } else { -1 }], |r| {
        let success: u32 = r.get(9)?;
        let failed: u32 = r.get(10)?;
        Ok(Task {
            id: r.get(0)?,
            from_ms: r.get(1)?,
            to_ms: r.get(2)?,
            started_ms: r.get(3)?,
            ended_ms: r.get(4)?,
            status: read_status(r.get_ref(5)?.as_str()?)?,
            error: r.get(6)?,
            trigger: match r.get_ref(12)?.as_str()? {
                "scheduled" => TaskTrigger::Scheduled,
                "manual" => TaskTrigger::Manual,
                _ => return Err(rusqlite::Error::InvalidQuery),
            },
            post_id: r.get(13)?,
            current: r.get(7)?,
            total: r.get(8)?,
            success,
            failed,
            completed: success + failed,
            added: r.get(11)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn details(data: &Path, id: i64) -> ImportResult<Vec<AuthorRecord>> {
    let db = db::open(data)?;
    let mut stmt = db.prepare(
        "SELECT a.handle,a.from_ms,t.to_ms,a.status,a.added,a.error,t.trigger
         FROM short_post_task_authors a JOIN short_post_tasks t ON t.id=a.task_id
         WHERE a.task_id=?1 ORDER BY a.account_id",
    )?;
    let rows = stmt.query_map([id], |r| {
        let from_ms: i64 = r.get(1)?;
        let to_ms: i64 = r.get(2)?;
        let scheduled = r.get_ref(6)?.as_str()? == "scheduled";
        Ok(AuthorRecord {
            has_screenshot: false,
            handle: r.get(0)?,
            from_ms,
            to_ms,
            covered_through_ms: (scheduled && from_ms > to_ms).then_some(from_ms),
            status: r
                .get::<_, Option<String>>(3)?
                .as_deref()
                .map(read_status)
                .transpose()?,
            added: r.get(4)?,
            error: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
