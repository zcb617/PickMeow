use crate::{
    db,
    models::{batch::Operation, ImportResult},
};
use rusqlite::params;
use std::path::Path;

pub fn save(data: &Path, op: &Operation) -> ImportResult<()> {
    db::open(data)?.execute(
        "INSERT INTO manual_tasks(started_ms,kind,target,article_id,outcome,summary,message)
         VALUES (?,?,?,?,?,?,?)",
        params![op.started, op.kind, op.target, op.article, op.outcome, op.summary, op.message],
    )?;
    Ok(())
}

pub fn list(data: &Path) -> ImportResult<Vec<Operation>> {
    let db = db::open(data)?;
    // V6 already journals manual observations atomically with their snapshots.
    let mut stmt=db.prepare(
        "SELECT t.started_ms,t.kind,COALESCE(NULLIF(a.title,''),t.target),a.article_id,t.outcome,t.summary,t.message
         FROM manual_tasks t LEFT JOIN articles a USING(article_id)
         UNION ALL
         SELECT r.at_ms,'metrics',COALESCE(NULLIF(a.title,''),a.article_id),a.article_id,r.outcome,'',r.message
         FROM metric_reviews r JOIN articles a USING(article_id) WHERE r.run_id IS NULL
         ORDER BY 1 DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(Operation {
            started: r.get(0)?,
            kind: r.get(1)?,
            target: r.get(2)?,
            article: r.get(3)?,
            outcome: r.get(4)?,
            summary: r.get(5)?,
            message: r.get(6)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}
