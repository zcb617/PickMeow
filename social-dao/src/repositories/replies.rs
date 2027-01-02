use crate::{
    db,
    models::{short_post::ShortPost, ImportResult},
};
use rusqlite::params;
use std::path::Path;

pub struct Candidate {
    pub id: String,
    pub handle: String,
    pub published: Option<i64>,
    pub last_success_ms: Option<i64>,
    pub previous: Option<u64>,
    pub latest_ms: Option<i64>,
}

pub fn candidates(
    data: &Path,
    handles: &[String],
    articles: bool,
    posts: bool,
    attempted_before: i64,
    first_reply_threshold: u32,
    limit: u32,
) -> ImportResult<Vec<Candidate>> {
    let db = db::open(data)?;
    let mut query = db.prepare("WITH roots(id,handle,published,is_post) AS (
        SELECT article_id,ltrim(author_handle,'@'),published_ms,0 FROM articles WHERE ?1
        UNION ALL
        SELECT post_id,ltrim(json_extract(payload,'$.author.handle'),'@'),json_extract(payload,'$.published_ms'),1 FROM short_posts WHERE ?2
    ) SELECT id,handle,published,r.platform_count,
        (SELECT max(json_extract(payload,'$.published_ms')) FROM x_replies WHERE root_id=id),
        CASE WHEN r.error IS NULL THEN r.last_attempt_ms END
        FROM roots
        LEFT JOIN x_reply_scans r ON r.root_id=id
        WHERE coalesce(r.finished,0)=0 AND handle COLLATE NOCASE IN (SELECT value FROM json_each(?3))
          AND (r.last_attempt_ms IS NULL OR r.last_attempt_ms < ?4)
          AND (NOT is_post OR r.root_id IS NOT NULL OR id NOT IN (
              SELECT post_id FROM short_post_metrics
              WHERE observed_ms >= ?4 AND coalesce(json_extract(metrics_json,'$.replies'),0) <= ?5
                AND rowid IN (SELECT min(rowid) FROM short_post_metrics GROUP BY post_id)
          ))
        GROUP BY id ORDER BY r.last_attempt_ms ASC,id ASC LIMIT ?6")?;
    let rows = query.query_map(
        params![
            articles,
            posts,
            serde_json::to_string(handles)?,
            attempted_before,
            first_reply_threshold,
            limit
        ],
        |r| {
            Ok(Candidate {
                id: r.get(0)?,
                handle: r.get(1)?,
                published: r.get(2)?,
                previous: r.get::<_, Option<i64>>(3)?.and_then(|n| n.try_into().ok()),
                latest_ms: r.get(4)?,
                last_success_ms: r.get(5)?,
            })
        },
    )?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn finish_without_scan(data: &Path, ids: &[&str]) -> ImportResult<()> {
    db::open(data)?.execute(
        "UPDATE x_reply_scans SET finished=1 WHERE root_id IN (SELECT value FROM json_each(?1))",
        [serde_json::to_string(ids)?],
    )?;
    Ok(())
}

fn upsert_posts(
    tx: &rusqlite::Transaction<'_>,
    root: &str,
    posts: &[ShortPost],
) -> ImportResult<()> {
    let mut insert = tx.prepare("INSERT INTO x_replies(root_id,post_id,parent_id,payload) VALUES(?1,?2,?3,?4)
        ON CONFLICT(root_id,post_id) DO UPDATE SET parent_id=excluded.parent_id, payload=excluded.payload")?;
    for post in posts {
        let parent = post
            .replying_to
            .as_ref()
            .and_then(|r| r.post_id.as_deref())
            .ok_or("回帖缺少回复对象")?;
        insert.execute(params![root, post.id, parent, serde_json::to_string(post)?])?;
    }
    Ok(())
}

/// 每采集到一页回帖即独立提交，避免后续翻页异常或让出浏览器时丢失已获取的评论。
pub fn save_page(data: &Path, root: &str, posts: &[ShortPost]) -> ImportResult<()> {
    if posts.is_empty() {
        return Ok(());
    }
    let mut db = db::open(data)?;
    let tx = db.transaction()?;
    tx.execute(
        "INSERT OR IGNORE INTO x_reply_scans(root_id) VALUES(?1)",
        [root],
    )?;
    upsert_posts(&tx, root, posts)?;
    tx.commit()?;
    Ok(())
}

/// 仅在确认本次采集完成后更新轮询状态、平台回帖数和结束标记。
pub fn complete(
    data: &Path,
    root: &str,
    at: i64,
    count: Option<u64>,
    finished: bool,
) -> ImportResult<()> {
    let count = count.map(i64::try_from).transpose()?;
    db::open(data)?.execute(
        "INSERT INTO x_reply_scans(root_id,last_attempt_ms,platform_count,finished) VALUES(?1,?2,?3,?4)
        ON CONFLICT(root_id) DO UPDATE SET last_attempt_ms=excluded.last_attempt_ms,
        platform_count=excluded.platform_count,finished=excluded.finished,error=NULL",
        params![root, at, count, finished],
    )?;
    Ok(())
}

pub fn save(
    data: &Path,
    root: &str,
    at: i64,
    count: Option<u64>,
    finished: bool,
    posts: &[ShortPost],
) -> ImportResult<()> {
    let count = count.map(i64::try_from).transpose()?;
    let mut db = db::open(data)?;
    let tx = db.transaction()?;
    tx.execute("INSERT INTO x_reply_scans(root_id,last_attempt_ms,platform_count,finished) VALUES(?1,?2,?3,?4)
        ON CONFLICT(root_id) DO UPDATE SET last_attempt_ms=excluded.last_attempt_ms,
        platform_count=excluded.platform_count,finished=excluded.finished,error=NULL", params![root,at,count,finished])?;
    upsert_posts(&tx, root, posts)?;
    tx.commit()?;
    Ok(())
}

pub fn list(data: &Path, root: &str) -> ImportResult<crate::models::short_post::ReplyList> {
    use rusqlite::OptionalExtension;
    let mut db = db::open(data)?;
    let tx = db.transaction()?;
    let success = tx
        .query_row(
            "SELECT error IS NULL FROM x_reply_scans WHERE root_id=?1",
            [root],
            |row| row.get(0),
        )
        .optional()?;
    let mut query = tx.prepare("SELECT payload FROM x_replies WHERE root_id=?1 ORDER BY json_extract(payload,'$.published_ms'),post_id")?;
    let mut rows = query.query([root])?;
    let mut posts = Vec::new();
    while let Some(row) = rows.next()? {
        posts.push(serde_json::from_str(&row.get::<_, String>(0)?)?);
    }
    Ok(crate::models::short_post::ReplyList { success, posts })
}

pub struct ExternalComment {
    pub post: ShortPost,
    pub parent_id: String,
}

pub struct ExternalComments {
    pub root_type: String,
    pub root_author: String,
    pub scan: crate::models::api::ReplyScan,
    pub comments: Vec<ExternalComment>,
}

pub fn read_external_comments(data: &Path, id: &str) -> ImportResult<Option<ExternalComments>> {
    use rusqlite::{Connection, OpenFlags, OptionalExtension};
    let mut db = Connection::open_with_flags(
        data.join("library.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    let tx = db.transaction()?;
    let root = tx.query_row("WITH root(kind,author) AS (
        SELECT 'article',author_handle FROM articles WHERE article_id=?1
        UNION ALL SELECT 'short_post',json_extract(payload,'$.author.handle') FROM short_posts WHERE post_id=?1 LIMIT 1
        ) SELECT kind,author,CASE WHEN r.root_id IS NOT NULL THEN r.error IS NOT NULL END,coalesce(r.finished,0),r.last_attempt_ms,r.platform_count
        FROM root LEFT JOIN x_reply_scans r ON r.root_id=?1", [id], |row| Ok((
            row.get::<_, String>(0)?, row.get::<_, String>(1)?,
            crate::models::api::ReplyScan::from_observation(row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?)
        ))).optional()?;
    let Some((root_type, root_author, scan)) = root else {
        return Ok(None);
    };
    let mut comments = Vec::new();
    if scan.scan_status != "not_collected" {
        let mut query =
            tx.prepare("SELECT post_id,parent_id,payload FROM x_replies WHERE root_id=?1")?;
        let mut rows = query.query([id])?;
        while let Some(row) = rows.next()? {
            let mut post: ShortPost = serde_json::from_str(row.get_ref(2)?.as_str()?)?;
            post.id = row.get(0)?;
            comments.push(ExternalComment {
                post,
                parent_id: row.get(1)?,
            });
        }
    }
    Ok(Some(ExternalComments {
        root_type,
        root_author,
        scan,
        comments,
    }))
}

#[cfg(test)]
mod tests;

pub fn failure(data: &Path, root: &str, at: i64, message: &str) -> ImportResult<()> {
    db::open(data)?.execute(
        "INSERT INTO x_reply_scans(root_id,error,last_attempt_ms) VALUES(?1,?2,?3)
        ON CONFLICT(root_id) DO UPDATE SET error=excluded.error,last_attempt_ms=excluded.last_attempt_ms",
        params![root, message,at],
    )?;
    Ok(())
}
