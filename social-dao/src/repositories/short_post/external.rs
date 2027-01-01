//! Read-only snapshot of the V18 short-post archive. No collection or media fallback.
use super::media::LocalMedia;
use crate::models::{
    api::ReplyScan,
    short_post::{ArchivedShortPost, ShortPost},
    ImportResult,
};
use rusqlite::{Connection, OpenFlags};
use std::{collections::HashMap, path::Path};

pub struct ExternalPost {
    pub archived: ArchivedShortPost,
    pub local: LocalMedia,
    pub collected_count: i64,
    pub observed_ms: Option<i64>,
    pub scan: ReplyScan,
}

pub fn read_external(data: &Path, id: Option<&str>) -> ImportResult<Vec<ExternalPost>> {
    let mut db = Connection::open_with_flags(
        data.join("library.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    let tx = db.transaction()?;
    let mut reposters = HashMap::<String, Vec<_>>::new();
    {
        let mut query = tx.prepare("SELECT post_id,reposted_by_json FROM short_post_sources WHERE reposted_by_json IS NOT NULL AND (?1 IS NULL OR post_id=?1) ORDER BY post_id,account_id")?;
        let mut rows = query.query([id])?;
        while let Some(row) = rows.next()? {
            reposters
                .entry(row.get(0)?)
                .or_default()
                .push(serde_json::from_str(row.get_ref(1)?.as_str()?)?);
        }
    }
    let mut query = tx.prepare("SELECT post_id,payload,favorite_ms IS NOT NULL,
        (SELECT count(*) FROM x_replies WHERE root_id=p.post_id),
        (SELECT max(observed_ms) FROM short_post_metrics WHERE post_id=p.post_id),
        (SELECT metrics_json FROM short_post_metrics WHERE post_id=p.post_id ORDER BY observed_ms DESC,task_id DESC,account_id DESC LIMIT 1),
        CASE WHEN r.root_id IS NOT NULL THEN r.error IS NOT NULL END,coalesce(r.finished,0),r.last_attempt_ms,r.platform_count
        FROM short_posts p LEFT JOIN x_reply_scans r ON r.root_id=p.post_id WHERE ?1 IS NULL OR post_id=?1")?;
    let mut rows = query.query([id])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let payload: String = row.get(1)?;
        let mut post: ShortPost = serde_json::from_str(&payload)?;
        post.id = row.get(0)?;
        if let Some(metrics) = row.get::<_, Option<String>>(5)? {
            post.metrics = serde_json::from_str(&metrics)?;
        }
        let scan = ReplyScan::from_observation(row.get(6)?, row.get(7)?, row.get(8)?, row.get(9)?);
        result.push(ExternalPost {
            scan,
            collected_count: row.get(3)?,
            observed_ms: row.get(4)?,
            local: LocalMedia::from_payload(&payload),
            archived: ArchivedShortPost {
                reposters: reposters.remove(&post.id).unwrap_or_default(),
                post,
                favorite: row.get(2)?,
            },
        });
    }
    Ok(result)
}
