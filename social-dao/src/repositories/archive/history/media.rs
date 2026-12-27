use crate::{
    db,
    models::{batch::Attempt, ImportResult},
};
use rusqlite::{params, Transaction};
use std::path::Path;

pub(super) fn link(
    tx: &Transaction,
    id: i64,
    sequence: usize,
    articles: &[(String, usize)],
) -> ImportResult<()> {
    for (article, count) in articles {
        tx.execute(
            "INSERT INTO batch_media(run_id,sequence,article_id,remaining) VALUES(?1,?2,?3,?4)",
            params![
                id,
                i64::try_from(sequence)?,
                article,
                i64::try_from(*count)?
            ],
        )?;
    }
    Ok(())
}

pub fn legacy(data: &Path) -> ImportResult<Vec<(i64, i64, Attempt)>> {
    let db = db::open(data)?;
    let mut stmt = db.prepare("SELECT a.run_id, COALESCE(json_extract(p.detail,'$.at'), json_extract(r.snapshot,'$.started')),a.detail
        FROM batch_attempts a JOIN batch_runs r ON r.id=a.run_id
        LEFT JOIN batch_attempts p ON p.run_id=a.run_id AND p.sequence=a.sequence-1
        WHERE a.media_indexed=0 ORDER BY a.run_id,a.sequence")?;
    let mut rows = stmt.query([])?;
    let mut result = vec![];
    while let Some(row) = rows.next()? {
        result.push((
            row.get(0)?,
            row.get(1)?,
            serde_json::from_str(&row.get::<_, String>(2)?)?,
        ));
    }
    Ok(result)
}

pub fn candidates(
    data: &Path,
    handle: &str,
    from: i64,
    to: i64,
) -> ImportResult<Vec<(String, usize)>> {
    let db = db::open(data)?;
    let mut stmt = db.prepare("SELECT a.article_id,a.relative_dir,
        (SELECT count(*) FROM blocks b WHERE b.article_id=a.article_id AND b.missing_reason IS NOT NULL),
        min(s.collected_ms) AS first_ms FROM articles a JOIN metric_snapshots s USING(article_id)
        WHERE a.archive_root=?1 AND a.author_handle=?2 COLLATE NOCASE AND a.content_state='full'
        GROUP BY a.article_id HAVING first_ms BETWEEN ?3 AND ?4 ORDER BY first_ms,a.article_id")?;
    let root = data.join("采集数据/X");
    let mut rows = stmt.query(params![
        root.to_string_lossy(),
        format!("@{handle}"),
        from,
        to
    ])?;
    let mut articles = vec![];
    while let Some(row) = rows.next()? {
        let extra = super::super::repair::extra_count(data, &row.get::<_, String>(1)?)?;
        articles.push((row.get(0)?, usize::try_from(row.get::<_, i64>(2)? + extra)?));
    }
    Ok(articles)
}

pub fn index_legacy(
    data: &Path,
    id: i64,
    sequence: usize,
    articles: &[(String, usize)],
) -> ImportResult<()> {
    let mut db = db::open(data)?;
    let tx = db.transaction()?;
    if tx.execute("UPDATE batch_attempts SET media_indexed=1 WHERE run_id=?1 AND sequence=?2 AND media_indexed=0",params![id,i64::try_from(sequence)?])?==1 {
        link(&tx,id,sequence,articles)?;
    }
    tx.commit()?;
    Ok(())
}

pub fn pending(data: &Path, id: i64) -> ImportResult<Vec<(String, String, usize)>> {
    let db = db::open(data)?;
    let mut stmt=db.prepare("SELECT m.article_id,a.title,m.remaining FROM batch_media m
        JOIN articles a USING(article_id) JOIN batch_runs r ON r.id=m.run_id
        WHERE m.run_id=?1 AND r.state!='running' AND m.remaining>0 ORDER BY m.sequence,m.article_id")?;
    let mut rows = stmt.query([id])?;
    let mut result = vec![];
    while let Some(row) = rows.next()? {
        result.push((
            row.get(0)?,
            row.get(1)?,
            usize::try_from(row.get::<_, i64>(2)?)?,
        ));
    }
    Ok(result)
}

pub fn start(data: &Path, id: i64, planned: usize) -> ImportResult<()> {
    if db::open(data)?.execute(
        "UPDATE batch_runs SET media_plan=?1,media_saved=0 WHERE id=?2 AND state!='running'",
        params![i64::try_from(planned)?, id],
    )? != 1
    {
        return Err("未找到已结束的任务".into());
    }
    Ok(())
}

pub(in crate::repositories::archive) fn repaired(
    tx: &Transaction,
    article: &str,
    run: Option<i64>,
    saved: usize,
    remaining: usize,
) -> ImportResult<()> {
    tx.execute(
        "UPDATE batch_media SET remaining=?1 WHERE article_id=?2",
        params![i64::try_from(remaining)?, article],
    )?;
    if let Some(id) = run {
        tx.execute(
            "UPDATE batch_runs SET media_saved=media_saved+?1 WHERE id=?2",
            params![i64::try_from(saved)?, id],
        )?;
    }
    Ok(())
}
