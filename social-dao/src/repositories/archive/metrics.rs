pub use super::parse::snapshot;
use crate::{
    db,
    models::{
        archive::Snapshot,
        metrics::{Candidate, Failure, Review, Schedule},
        ImportResult,
    },
};
use rusqlite::{params, Connection};
use std::path::Path;

pub(super) fn insert(
    db: &Connection,
    id: &str,
    s: &Snapshot,
    schedule: Option<Schedule>,
    origin: &str,
) -> ImportResult<usize> {
    Ok(db.execute(
        "INSERT INTO metric_snapshots
        (article_id,collected_ms,collected_raw,views,likes,bookmarks,replies,reposts,metrics_raw,slot_ms,run_id,origin)
        VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12) ON CONFLICT(article_id,collected_ms) DO NOTHING",
        params![id,s.ms,s.raw_time,s.values[0],s.values[1],s.values[2],s.values[3],s.values[4],s.raw,schedule.map(|x|x.slot),schedule.map(|x|x.run),origin],
    )?)
}

pub fn candidates(
    data: &Path,
    id: Option<&str>,
    from: Option<i64>,
) -> ImportResult<Vec<Candidate>> {
    let db = db::open(data)?;
    let mut stmt = db.prepare(
        "SELECT article_id,author_handle,source_url,title,published_ms,
        (SELECT max(slot_ms) FROM metric_snapshots WHERE article_id=a.article_id AND slot_ms IS NOT NULL)
        FROM articles a WHERE (?1 IS NULL OR article_id=?1) AND (?2 IS NULL OR published_ms>=?2)
        ORDER BY published_ms DESC,article_id")?;
    let rows = stmt.query_map(params![id, from], |r| {
        Ok(Candidate {
            id: r.get(0)?,
            handle: r.get(1)?,
            url: r.get(2)?,
            title: r.get(3)?,
            published: r.get(4)?,
            last_slot: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn history(data: &Path, id: &str) -> ImportResult<Vec<Snapshot>> {
    let db = db::open(data)?;
    let mut stmt = db.prepare(
        "SELECT collected_ms,collected_raw,views,likes,bookmarks,replies,reposts,metrics_raw
         FROM metric_snapshots WHERE article_id=?1 ORDER BY collected_ms DESC",
    )?;
    let rows = stmt.query_map([id], |r| {
        Ok(Snapshot {
            ms: r.get(0)?,
            raw_time: r.get(1)?,
            values: [r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?],
            raw: r.get(7)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn plan(data: &Path, run: i64, count: usize) -> ImportResult<()> {
    db::open(data)?.execute(
        "UPDATE batch_runs SET review_plan=?1 WHERE id=?2",
        params![count as i64, run],
    )?;
    Ok(())
}

pub enum ResultEntry<'a> {
    Success(&'a Snapshot),
    Failed(&'a Failure),
    Skipped(i64),
}

pub fn record(
    data: &Path,
    id: &str,
    schedule: Option<Schedule>,
    entry: ResultEntry<'_>,
) -> ImportResult<()> {
    let mut db = db::open(data)?;
    let tx = db.transaction()?;
    let (at, outcome, message) = match entry {
        ResultEntry::Success(s) => {
            let origin = if schedule.is_some() {
                "scheduled"
            } else {
                "manual"
            };
            if insert(&tx, id, s, schedule, origin)? != 1 {
                return Err("该观测时间已存在".into());
            }
            (s.ms, "success", None)
        }
        ResultEntry::Failed(f) => (f.at, "failed", Some(&f.message)),
        ResultEntry::Skipped(at) => (at, "skipped", None),
    };
    tx.execute(
        "INSERT INTO metric_reviews(run_id,article_id,at_ms,outcome,message) VALUES (?,?,?,?,?)",
        params![schedule.map(|s| s.run), id, at, outcome, message],
    )?;
    tx.commit()?;
    Ok(())
}

fn failures(db: &Connection, run: i64) -> ImportResult<Vec<Failure>> {
    let mut stmt = db.prepare(
        "SELECT article_id,title,at_ms,message FROM metric_reviews JOIN articles USING(article_id)
         WHERE run_id IS ?1 AND outcome='failed' ORDER BY at_ms DESC",
    )?;
    let rows = stmt.query_map([run], |r| {
        Ok(Failure {
            id: r.get(0)?,
            title: r.get(1)?,
            at: r.get(2)?,
            message: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}
pub(super) fn summary(
    db: &Connection,
    run: i64,
    planned: Option<u32>,
) -> ImportResult<Option<Review>> {
    let Some(planned) = planned else {
        return Ok(None);
    };
    let (success, skipped) = db.query_row(
        "SELECT count(*) FILTER(WHERE outcome='success'),count(*) FILTER(WHERE outcome='skipped')
         FROM metric_reviews WHERE run_id=?1",
        [run],
        |r| Ok((r.get::<_, u32>(0)? as usize, r.get::<_, u32>(1)? as usize)),
    )?;
    Ok(Some(Review {
        planned: planned as usize,
        success,
        skipped,
        failures: failures(db, run)?,
    }))
}
