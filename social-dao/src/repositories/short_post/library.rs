use super::media::LocalMedia;
use crate::{
    db,
    models::{
        short_post::{ArchivedShortPost, ShortPost},
        ImportResult,
    },
};
use rusqlite::{Connection, OptionalExtension};
use std::{collections::HashMap, path::Path};

pub fn list_posts(data: &Path) -> ImportResult<Vec<ArchivedShortPost>> {
    let mut db = db::open(data)?;
    let tx = db.transaction()?;
    let mut reposters = HashMap::<String, Vec<_>>::new();
    {
        let mut query = tx.prepare(
            "SELECT post_id,reposted_by_json FROM short_post_sources
             WHERE reposted_by_json IS NOT NULL ORDER BY post_id,account_id",
        )?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            reposters
                .entry(row.get(0)?)
                .or_default()
                .push(serde_json::from_str(row.get_ref(1)?.as_str()?)?);
        }
    }
    let mut query = tx.prepare("SELECT post_id,payload FROM short_posts")?;
    let mut rows = query.query([])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let mut post: ShortPost = serde_json::from_str(row.get_ref(1)?.as_str()?)?;
        post.id = row.get(0)?;
        result.push(ArchivedShortPost {
            reposters: reposters.remove(&post.id).unwrap_or_default(),
            post,
        });
    }
    Ok(result)
}

pub(super) fn payload(db: &Connection, id: &str) -> ImportResult<Option<String>> {
    Ok(db
        .query_row(
            "SELECT payload FROM short_posts WHERE post_id=?1",
            [id],
            |row| row.get(0),
        )
        .optional()?)
}

pub fn read_post(data: &Path, id: &str) -> ImportResult<Option<(ShortPost, LocalMedia)>> {
    let Some(payload) = payload(&db::open(data)?, id)? else {
        return Ok(None);
    };
    Ok(Some((
        serde_json::from_str(&payload)?,
        LocalMedia::from_payload(&payload),
    )))
}
