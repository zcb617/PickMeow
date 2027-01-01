use super::{json_column, read_date, Bilibili};
use crate::models::{
    bilibili::{
        Attempt, AttemptResult, AttemptStage, AttemptStatus, AttemptTarget, NewTask,
        RestrictionEvent, Task, TaskDetails, TaskStatus, Window,
    },
    ImportResult,
};
use chrono::NaiveDate;
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction, TransactionBehavior};
use serde::{de::DeserializeOwned, Serialize};

// In-round retries can resolve their own attempt. Across rounds, use the channel's
// durable successful progress and require a subsequent complete run through the failed day.
// The attempt order distinguishes a later failure from an earlier success on the same day.
const UNRESOLVED: &str = "a.status IN ('partial','failed','interrupted') AND CASE a.stage
    WHEN 'transcript' THEN NOT EXISTS(SELECT 1 FROM bilibili_video_parts WHERE video_id=a.video_id AND collected_ms IS NOT NULL)
      AND NOT EXISTS(SELECT 1 FROM bilibili_videos v WHERE v.bvid=a.video_id AND v.part_count>1
        AND (SELECT count(*) FROM bilibili_video_parts WHERE bvid=v.bvid)=v.part_count
        AND EXISTS(SELECT 1 FROM bilibili_tasks source WHERE source.id=a.task_id AND source.kind='link'))
      AND NOT EXISTS(SELECT 1 FROM bilibili_attempts later WHERE later.video_id=a.video_id
        AND later.stage='transcript' AND later.status='skipped' AND later.task_id>a.task_id)
    WHEN 'channel' THEN NOT EXISTS(
        SELECT 1 FROM bilibili_attempts later JOIN bilibili_tasks t2 ON t2.id=later.task_id
        WHERE later.account_id=a.account_id AND later.stage='channel'
          AND later.status='success' AND later.complete_scan=1
          AND (later.task_id,later.sequence)>(a.task_id,a.sequence)
          AND later.to_date>=a.to_date
          AND (later.task_id=a.task_id OR (t2.trigger='retry' AND t2.source_task_id=a.task_id AND later.from_date<=a.from_date) OR (t2.trigger IN ('scheduled','retry') AND EXISTS(
            SELECT 1 FROM bilibili_channel_sync sync WHERE sync.account_id=a.account_id
              AND sync.through_date>=later.to_date)))
    ) ELSE 0 END";

const TASK: &str =
    "t.id,t.kind,t.trigger,t.source_task_id,t.planned_ms,t.started_ms,t.ended_ms,t.status,t.error";

fn task_columns() -> String {
    format!(
        "{TASK},coalesce((SELECT sum(added) FROM bilibili_attempts WHERE task_id=t.id),0),
        (SELECT count(DISTINCT CASE a.stage WHEN 'channel'
            THEN 'channel:'||a.account_id
            ELSE 'video:'||a.video_id END)
         FROM bilibili_attempts a WHERE a.task_id=t.id AND {UNRESOLVED}),
        EXISTS(SELECT 1 FROM bilibili_attempts a WHERE a.task_id=t.id
            AND a.stage IN ('channel','transcript') AND a.status IN ('partial','failed','interrupted')
            AND NOT EXISTS(SELECT 1 FROM bilibili_attempts newer WHERE newer.task_id=a.task_id
                AND newer.stage=a.stage AND newer.account_id IS a.account_id AND newer.video_id IS a.video_id AND newer.sequence>a.sequence)),
        coalesce((SELECT sum(placeholders_added) FROM bilibili_attempts WHERE task_id=t.id),0)"
    )
}

fn enum_text(value: impl Serialize) -> ImportResult<String> {
    match serde_json::to_value(value)? {
        serde_json::Value::String(text) => Ok(text),
        _ => Err("B 站 任务状态不是枚举值".into()),
    }
}

fn read_enum<T: DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<T> {
    serde_json::from_value(serde_json::Value::String(row.get(index)?)).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn read_task(r: &Row<'_>) -> rusqlite::Result<Task> {
    let unresolved = r.get(10)?;
    Ok(Task {
        id: r.get(0)?,
        kind: read_enum(r, 1)?,
        trigger: read_enum(r, 2)?,
        source_task_id: r.get(3)?,
        planned_ms: r.get(4)?,
        started_ms: r.get(5)?,
        ended_ms: r.get(6)?,
        status: read_enum(r, 7)?,
        error: r.get(8)?,
        added: r.get(9)?,
        placeholders_added: r.get(12)?,
        unresolved,
        resolved: unresolved == 0 && r.get(11)?,
    })
}

fn read_attempt(r: &Row<'_>) -> rusqlite::Result<Attempt> {
    let stage = read_enum(r, 1)?;
    let status = read_enum(r, 9)?;
    let window = read_date(r, 6)?
        .zip(read_date(r, 7)?)
        .map(|(from_date, to_date)| Window { from_date, to_date });
    let needs_repair = stage != AttemptStage::Metrics
        && matches!(
            status,
            AttemptStatus::Partial | AttemptStatus::Failed | AttemptStatus::Interrupted
        );
    Ok(Attempt {
        sequence: r.get(0)?,
        target: AttemptTarget {
            stage,
            account_id: r.get(2)?,
            channel_id: r.get(3)?,
            video_id: r.get(4)?,
            name: r.get(5)?,
            window,
            automatic_retry: r.get(8)?,
        },
        result: AttemptResult {
            status,
            added: r.get(10)?,
            placeholders_added: r.get(16)?,
            complete_scan: r.get(11)?,
            failures: json_column(r, 12)?,
            reason: r.get(13)?,
        },
        resolved: needs_repair && !r.get::<_, bool>(14)?,
        restrictions: json_column(r, 15)?,
    })
}

fn append_attempt(db: &Connection, task_id: i64, target: &AttemptTarget) -> ImportResult<i64> {
    db.query_row(
        "INSERT INTO bilibili_attempts(task_id,sequence,stage,account_id,channel_id,video_id,
            target_name,from_date,to_date,automatic_retry,status)
         SELECT ?1,coalesce((SELECT max(sequence) FROM bilibili_attempts WHERE task_id=?1),0)+1,
            ?2,?3,?4,?5,?6,?7,?8,?9,'pending'
         WHERE EXISTS(SELECT 1 FROM bilibili_tasks WHERE id=?1 AND status='running')
           AND (?3 IS NULL OR EXISTS(SELECT 1 FROM followed_accounts WHERE id=?3 AND platform='bilibili'))
         RETURNING sequence",
        params![task_id, enum_text(target.stage)?, target.account_id, target.channel_id, target.video_id,
            target.name, target.window.map(|w| w.from_date.to_string()), target.window.map(|w| w.to_date.to_string()), target.automatic_retry],
        |r| r.get(0),
    ).optional()?.ok_or_else(|| "B 站 任务未在运行或尝试账号不符".into())
}

fn interrupt_attempts(db: &Connection, task_id: i64, reason: Option<&str>) -> ImportResult<()> {
    db.execute(
        "UPDATE bilibili_attempts SET status='interrupted',reason=?2
         WHERE status IN ('pending','running') AND task_id=?1
           AND EXISTS(SELECT 1 FROM bilibili_tasks WHERE id=task_id AND status='running')",
        params![task_id, reason],
    )?;
    Ok(())
}

fn update_attempt(
    db: &Connection,
    task_id: i64,
    sequence: i64,
    channel_id: Option<&str>,
    result: &AttemptResult,
) -> ImportResult<()> {
    if matches!(
        result.status,
        AttemptStatus::Pending | AttemptStatus::Running
    ) {
        return Err("B 站 采集项结果未结束".into());
    }
    let changed = db.execute(
        "UPDATE bilibili_attempts SET status=?3,complete_scan=?4,failures=?5,reason=?6,
            channel_id=coalesce(channel_id,?7,CASE WHEN stage='transcript' THEN (
                SELECT v.channel_id FROM bilibili_video_parts p JOIN bilibili_videos v ON v.bvid=p.bvid WHERE p.video_id=bilibili_attempts.video_id) END),
            target_name=coalesce(CASE WHEN stage='transcript' THEN (
                SELECT v.title FROM bilibili_video_parts p JOIN bilibili_videos v ON v.bvid=p.bvid WHERE p.video_id=bilibili_attempts.video_id) END,target_name)
         WHERE task_id=?1 AND sequence=?2 AND status IN ('pending','running')
           AND (?7 IS NULL OR channel_id IS NULL OR channel_id=?7)",
        params![
            task_id,
            sequence,
            enum_text(result.status)?,
            result.complete_scan,
            serde_json::to_string(&result.failures)?,
            result.reason,
            channel_id
        ],
    )?;
    if changed != 1 {
        return Err("B 站 采集项已结束或频道编号不符".into());
    }
    Ok(())
}

impl Bilibili {
    /// Atomically persists the task and all initial targets. False indicates a previously claimed slot.
    pub fn start_task(
        &self,
        task: &NewTask,
        targets: &[AttemptTarget],
    ) -> ImportResult<(i64, bool)> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let id = tx.query_row(
            "INSERT INTO bilibili_tasks(kind,trigger,source_task_id,planned_ms,started_ms,status)
             VALUES(?1,?2,?3,?4,?5,'running') ON CONFLICT(planned_ms) DO NOTHING RETURNING id",
            params![enum_text(task.kind)?, enum_text(task.trigger)?, task.source_task_id, task.planned_ms, task.started_ms],
            |r| r.get(0),
        ).optional()?;
        let (id, created) = match id {
            Some(id) => {
                for target in targets {
                    append_attempt(&tx, id, target)?;
                }
                (id, true)
            }
            None => (
                tx.query_row(
                    "SELECT id FROM bilibili_tasks WHERE planned_ms=?1",
                    [task.planned_ms],
                    |r| r.get(0),
                )?,
                false,
            ),
        };
        tx.commit()?;
        Ok((id, created))
    }

    pub fn scheduled_task(&self, planned_ms: i64) -> ImportResult<Option<Task>> {
        Ok(self
            .0
            .query_row(
                &format!(
                    "SELECT {} FROM bilibili_tasks t WHERE t.planned_ms=?1",
                    task_columns()
                ),
                [planned_ms],
                read_task,
            )
            .optional()?)
    }

    pub fn task(&self, id: i64) -> ImportResult<Option<Task>> {
        Ok(self
            .0
            .query_row(
                &format!(
                    "SELECT {} FROM bilibili_tasks t WHERE t.id=?1",
                    task_columns()
                ),
                [id],
                read_task,
            )
            .optional()?)
    }

    pub fn history(&self) -> ImportResult<Vec<Task>> {
        let mut stmt = self.0.prepare(&format!(
            "SELECT {} FROM bilibili_tasks t ORDER BY t.started_ms DESC,t.id DESC",
            task_columns()
        ))?;
        let rows = stmt.query_map([], read_task)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn details(&self, id: i64) -> ImportResult<Option<TaskDetails>> {
        let tx = self.0.unchecked_transaction()?;
        let task = tx
            .query_row(
                &format!(
                    "SELECT {} FROM bilibili_tasks t WHERE t.id=?1",
                    task_columns()
                ),
                [id],
                read_task,
            )
            .optional()?;
        let Some(task) = task else {
            return Ok(None);
        };
        let attempts = {
            let mut stmt = tx.prepare(&format!(
                "SELECT a.sequence,a.stage,a.account_id,a.channel_id,a.video_id,a.target_name,
                    a.from_date,a.to_date,a.automatic_retry,a.status,a.added,a.complete_scan,a.failures,a.reason,
                    ({UNRESOLVED}),a.restrictions,a.placeholders_added FROM bilibili_attempts a WHERE a.task_id=?1 ORDER BY a.sequence"
            ))?;
            let rows = stmt.query_map([id], read_attempt)?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        tx.commit()?;
        Ok(Some(TaskDetails { task, attempts }))
    }

    pub fn record_restriction(&self, task_id: i64, event: &RestrictionEvent) -> ImportResult<()> {
        // Channel tasks execute one attempt at a time, including metrics updates.
        let changed = self.0.execute(
            "UPDATE bilibili_attempts SET restrictions=json_insert(restrictions,'$[#]',json(?2))
             WHERE task_id=?1 AND status='running'",
            params![task_id, serde_json::to_string(event)?],
        )?;
        if changed != 1 {
            return Err("无法定位当前 B 站 采集项".into());
        }
        Ok(())
    }

    pub fn add_attempt(&self, task_id: i64, target: &AttemptTarget) -> ImportResult<i64> {
        append_attempt(&self.0, task_id, target)
    }

    /// Replace a link target only after the adapter has verified its canonical BV/part.
    pub fn resolve_video_target(
        &self,
        task_id: i64,
        sequence: i64,
        video_id: &str,
        channel_id: &str,
    ) -> ImportResult<()> {
        let changed = self.0.execute("UPDATE bilibili_attempts SET video_id=?3,channel_id=?4 WHERE task_id=?1 AND sequence=?2 AND stage='transcript' AND status='running'",params![task_id,sequence,video_id,channel_id])?;
        if changed != 1 {
            return Err("B 站链接采集项未在运行".into());
        }
        Ok(())
    }

    pub fn begin_attempt(&self, task_id: i64, sequence: i64) -> ImportResult<()> {
        let changed = self.0.execute(
            "UPDATE bilibili_attempts SET status='running' WHERE task_id=?1 AND sequence=?2 AND status='pending'",
            params![task_id, sequence],
        )?;
        if changed != 1 {
            return Err("B 站 采集项不在待执行状态".into());
        }
        Ok(())
    }

    pub fn finish_attempt(
        &self,
        task_id: i64,
        sequence: i64,
        channel_id: Option<&str>,
        result: &AttemptResult,
    ) -> ImportResult<()> {
        update_attempt(&self.0, task_id, sequence, channel_id, result)
    }

    pub fn finish_tracked_attempt(
        &self,
        (task_id, sequence): (i64, i64),
        channel_id: Option<&str>,
        result: &AttemptResult,
        account_id: i64,
        through_date: Option<NaiveDate>,
        error: Option<&str>,
    ) -> ImportResult<()> {
        let tx = self.0.unchecked_transaction()?;
        update_attempt(&tx, task_id, sequence, channel_id, result)?;
        super::progress::update_channel_progress(&tx, account_id, through_date, error)?;
        tx.commit()?;
        Ok(())
    }

    pub fn finish_task(
        &self,
        id: i64,
        status: TaskStatus,
        now_ms: i64,
        error: Option<&str>,
    ) -> ImportResult<()> {
        if status == TaskStatus::Running {
            return Err("B 站 任务结果未结束".into());
        }
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        if status == TaskStatus::Interrupted {
            interrupt_attempts(&tx, id, error)?;
        }
        let changed = tx.execute(
            "UPDATE bilibili_tasks SET status=?2,ended_ms=?3,error=?4 WHERE id=?1 AND status='running'
             AND NOT EXISTS(SELECT 1 FROM bilibili_attempts WHERE task_id=?1 AND status IN ('pending','running'))",
            params![id, enum_text(status)?, now_ms, error],
        )?;
        if changed != 1 {
            return Err("B 站 任务已结束或仍有未完成的采集项".into());
        }
        tx.commit()?;
        Ok(())
    }

    /// Only recover tasks protected by the caller's lease. A manual metrics task can
    /// be running while the next channel collection starts, and vice versa.
    pub fn recover(&self, metrics_only: bool) -> ImportResult<usize> {
        let tx = self.0.unchecked_transaction()?;
        let reason = "上次退出时 B 站 任务未完成";
        let mut stmt = tx.prepare(
            "SELECT id FROM bilibili_tasks WHERE status='running' AND (kind='metrics')=?1",
        )?;
        let ids = stmt
            .query_map([metrics_only], |row| row.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        for &id in &ids {
            interrupt_attempts(&tx, id, Some(reason))?;
            tx.execute(
                "UPDATE bilibili_tasks SET status='interrupted',error=?1 WHERE id=?2",
                params![reason, id],
            )?;
        }
        let recovered = ids.len();
        tx.commit()?;
        Ok(recovered)
    }

    /// Reclaims an interrupted slot without creating a new task or recomputing its windows.
    pub fn resume_scheduled(&self, id: i64) -> ImportResult<bool> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE bilibili_tasks SET status='running',ended_ms=NULL,error=NULL
             WHERE id=?1 AND trigger='scheduled' AND status='interrupted'",
            [id],
        )?;
        if changed == 1 {
            tx.execute(
                "INSERT INTO bilibili_attempts(task_id,sequence,stage,account_id,channel_id,video_id,
                    target_name,from_date,to_date,automatic_retry,status)
                 SELECT task_id,(SELECT max(sequence) FROM bilibili_attempts WHERE task_id=?1)
                    +row_number() OVER (ORDER BY a.sequence),stage,account_id,channel_id,video_id,
                    target_name,from_date,to_date,automatic_retry,'pending'
                 FROM bilibili_attempts a WHERE task_id=?1 AND status='interrupted'
                   AND NOT EXISTS(SELECT 1 FROM bilibili_attempts later WHERE later.task_id=a.task_id
                    AND later.sequence>a.sequence AND later.stage=a.stage AND later.account_id IS a.account_id
                    AND later.video_id IS a.video_id AND later.from_date IS a.from_date AND later.to_date IS a.to_date)",
                [id],
            )?;
        }
        tx.commit()?;
        Ok(changed == 1)
    }
}
