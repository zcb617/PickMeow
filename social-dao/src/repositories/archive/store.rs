use super::parse::{cover_file, safe_path};
use crate::models::{
    archive::{Article, ArticleVersion, Block, Row, Snapshot},
    article_format::validated_format,
    ImportResult,
};
use rusqlite::{params, Connection, OptionalExtension};

use std::path::{Path, PathBuf};

pub enum Action {
    Added,
    Updated,
    Skipped,
}

fn read_block(row: &rusqlite::Row<'_>) -> rusqlite::Result<Block> {
    let kind: String = row.get(0)?;
    let text: Option<String> = row.get(1)?;
    let format = row
        .get::<_, Option<String>>(5)
        .ok()
        .flatten()
        .and_then(|json| serde_json::from_str(&json).ok())
        .and_then(|format| validated_format(&kind, text.as_deref(), format));
    Ok(Block {
        kind,
        text,
        format,
        file: row.get(2)?,
        url: row.get(3)?,
        missing: row.get(4)?,
        online_video_url: None,
    })
}

fn format_json(block: &Block) -> rusqlite::Result<Option<String>> {
    block
        .format
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
}

pub fn detail(db: &Connection, id: &str) -> rusqlite::Result<Article> {
    let mut article = db.query_row(
        "SELECT article_id,source_url,author_handle,author_name,title,body,excerpt,content_state,
                published_ms,published_raw,archive_root,relative_dir FROM articles WHERE article_id=?1",
        [id], |r| Ok(Article {
            id: r.get(0)?, url: r.get(1)?, handle: r.get(2)?, author: r.get(3)?, title: r.get(4)?,
            body: r.get(5)?, excerpt: r.get(6)?, state: r.get(7)?, published_ms: r.get(8)?,
            published: r.get(9)?, root: r.get(10)?, relative: r.get(11)?, blocks: vec![],
        }))?;
    let mut stmt = db.prepare(
        "SELECT kind,text_content,relative_file,source_url,missing_reason,format_json
         FROM blocks WHERE article_id=?1 ORDER BY position",
    )?;
    article.blocks = stmt
        .query_map([id], read_block)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(article)
}

fn write_content(db: &Connection, a: &Article) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO articles (article_id,source_url,author_handle,author_name,title,body,excerpt,
                content_state,published_ms,published_raw,archive_root,relative_dir)
                VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)
                ON CONFLICT(article_id) DO UPDATE SET
                  source_url=excluded.source_url,author_handle=excluded.author_handle,
                  author_name=excluded.author_name,title=excluded.title,body=excluded.body,
                  excerpt=excluded.excerpt,content_state=excluded.content_state,
                  published_ms=excluded.published_ms,published_raw=excluded.published_raw,
                  archive_root=excluded.archive_root,relative_dir=excluded.relative_dir",
        params![
            a.id,
            a.url,
            a.handle,
            a.author,
            a.title,
            a.body,
            a.excerpt,
            a.state,
            a.published_ms,
            a.published,
            a.root,
            a.relative
        ],
    )?;
    db.execute("DELETE FROM blocks WHERE article_id=?1", [&a.id])?;
    let mut stmt = db.prepare(
        "INSERT INTO blocks
         (article_id,position,kind,text_content,relative_file,source_url,missing_reason,format_json)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
    )?;
    for (i, b) in a.blocks.iter().enumerate() {
        stmt.execute(params![
            a.id,
            i as i64,
            b.kind,
            b.text,
            b.file,
            b.url,
            b.missing,
            format_json(b)?
        ])?;
    }
    Ok(())
}

fn write_version_blocks(
    db: &Connection,
    version_id: i64,
    blocks: &[Block],
) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM article_version_blocks WHERE version_id=?1",
        [version_id],
    )?;
    let mut stmt = db.prepare(
        "INSERT INTO article_version_blocks
         (version_id,position,kind,text_content,relative_file,source_url,missing_reason,format_json)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
    )?;
    for (i, b) in blocks.iter().enumerate() {
        stmt.execute(params![
            version_id,
            i as i64,
            b.kind,
            b.text,
            b.file,
            b.url,
            b.missing,
            format_json(b)?
        ])?;
    }
    Ok(())
}

fn insert_version(
    db: &Connection,
    a: &Article,
    collected: Option<(i64, &str)>,
) -> rusqlite::Result<i64> {
    db.execute(
        "INSERT INTO article_versions
         (article_id,collected_ms,collected_raw,source_url,author_handle,author_name,title,body,
          excerpt,content_state,published_ms,published_raw,archive_root,relative_dir)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
        params![
            a.id,
            collected.map(|(ms, _)| ms),
            collected.map(|(_, raw)| raw),
            a.url,
            a.handle,
            a.author,
            a.title,
            a.body,
            a.excerpt,
            a.state,
            a.published_ms,
            a.published,
            a.root,
            a.relative
        ],
    )?;
    let version_id = db.last_insert_rowid();
    write_version_blocks(db, version_id, &a.blocks)?;
    Ok(version_id)
}

fn update_version(
    db: &Connection,
    version_id: i64,
    a: &Article,
    collected: Option<(i64, &str)>,
) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE article_versions SET
            collected_ms=COALESCE(?2, collected_ms),
            collected_raw=COALESCE(?3, collected_raw),
            source_url=?4, author_handle=?5, author_name=?6, title=?7, body=?8,
            excerpt=?9, content_state=?10, published_ms=?11, published_raw=?12,
            archive_root=?13, relative_dir=?14
         WHERE version_id=?1",
        params![
            version_id,
            collected.map(|(ms, _)| ms),
            collected.map(|(_, raw)| raw),
            a.url,
            a.handle,
            a.author,
            a.title,
            a.body,
            a.excerpt,
            a.state,
            a.published_ms,
            a.published,
            a.root,
            a.relative
        ],
    )?;
    write_version_blocks(db, version_id, &a.blocks)?;
    Ok(())
}

// Ensure an existing article row has a persisted version row before appending a newer one.
fn ensure_initial_version(db: &Connection, id: &str) -> rusqlite::Result<i64> {
    let existing: Option<i64> = db.query_row(
        "SELECT current_version_id FROM articles WHERE article_id=?1",
        [id],
        |r| r.get(0),
    )?;
    if let Some(vid) = existing {
        return Ok(vid);
    }
    let old = detail(db, id)?;
    let collected: Option<(i64, String)> = if old.state != "excerpt" {
        db.query_row(
            "SELECT collected_ms, collected_raw FROM metric_snapshots
             WHERE article_id=?1 AND (origin IS NULL OR origin='initial')
             ORDER BY collected_ms DESC LIMIT 1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
    } else {
        None
    };
    let vid = insert_version(
        db,
        &old,
        collected.as_ref().map(|(ms, raw)| (*ms, raw.as_str())),
    )?;
    db.execute(
        "UPDATE articles SET current_version_id=?1 WHERE article_id=?2",
        params![vid, id],
    )?;
    Ok(vid)
}

pub fn save(
    db: &mut Connection,
    item: Article,
    snapshot: Option<Snapshot>,
) -> ImportResult<(Action, Option<&'static str>)> {
    save_at(db, item, snapshot, None)
}

#[test]
fn article_save_waits_for_a_concurrent_post_writer() -> ImportResult<()> {
    use std::time::Duration;
    let dir = tempfile::tempdir()?;
    let mut article_db = crate::db::open(dir.path())?;
    let post_db = crate::db::open(dir.path())?;
    post_db.execute_batch(
        "BEGIN IMMEDIATE; INSERT INTO short_posts(post_id,payload) VALUES ('1','{}');",
    )?;
    let writer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        post_db.execute_batch("COMMIT;")
    });
    let article = Article {
        id: "42".into(),
        state: "full".into(),
        ..Default::default()
    };
    let result = save(&mut article_db, article, None);
    writer.join().unwrap()?;
    assert!(matches!(result?.0, Action::Added));
    assert_eq!(detail(&article_db, "42")?.id, "42");
    Ok(())
}

pub fn save_at(
    db: &mut Connection,
    mut item: Article,
    snapshot: Option<Snapshot>,
    schedule: Option<crate::models::metrics::Schedule>,
) -> ImportResult<(Action, Option<&'static str>)> {
    // Reserve the writer before reading: a concurrent post commit can otherwise
    // make a deferred read-to-write upgrade fail immediately with SQLITE_BUSY.
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let previous = detail(&tx, &item.id).optional()?;
    let mut action = Action::Skipped;
    let mut warning = None;
    let observed = snapshot.as_ref().map(|s| (s.ms, s.raw_time.as_str()));
    if let Some(old) = previous {
        let latest: Option<i64> = tx.query_row(
            "SELECT max(ms) FROM (
                SELECT max(collected_ms) AS ms FROM metric_snapshots WHERE article_id=?1
                UNION ALL
                SELECT max(collected_ms) AS ms FROM article_versions WHERE article_id=?1
            )",
            [&item.id],
            |r| r.get(0),
        )?;
        let multi_version: bool = tx.query_row(
            "SELECT count(*) > 1 FROM article_versions WHERE article_id=?1",
            [&item.id],
            |r| r.get(0),
        )?;
        let same_folder = item.root == old.root && item.relative == old.relative;
        let allow_replace = item.may_replace(&old, snapshot.as_ref().map(|s| s.ms), latest)
            && !(multi_version && !same_folder && snapshot.as_ref().map(|s| s.ms) <= latest);
        if !allow_replace {
            if old.excerpt.is_none() && item.excerpt.is_some() {
                tx.execute(
                    "UPDATE articles SET excerpt=?1 WHERE article_id=?2",
                    params![item.excerpt, item.id],
                )?;
                tx.execute(
                    "UPDATE article_versions SET excerpt=?1
                     WHERE version_id=(SELECT current_version_id FROM articles WHERE article_id=?2)",
                    params![item.excerpt, item.id],
                )?;
                action = Action::Updated;
            }
        } else {
            if item.excerpt.is_none() {
                item.excerpt.clone_from(&old.excerpt);
            }
            if old != item {
                write_content(&tx, &item)?;
                let current: Option<i64> = tx.query_row(
                    "SELECT current_version_id FROM articles WHERE article_id=?1",
                    [&item.id],
                    |r| r.get(0),
                )?;
                if let Some(vid) = current {
                    update_version(&tx, vid, &item, observed)?;
                } else {
                    let vid = insert_version(&tx, &item, observed)?;
                    tx.execute(
                        "UPDATE articles SET current_version_id=?1 WHERE article_id=?2",
                        params![vid, item.id],
                    )?;
                }
                action = Action::Updated;
            }
        }
    } else {
        write_content(&tx, &item)?;
        let vid = insert_version(&tx, &item, observed)?;
        tx.execute(
            "UPDATE articles SET current_version_id=?1 WHERE article_id=?2",
            params![vid, item.id],
        )?;
        action = Action::Added;
    }
    if let Some(s) = snapshot {
        let inserted = super::metrics::insert(&tx, &item.id, &s, schedule, "initial")?;
        if inserted == 0 {
            let existing: String = tx.query_row(
                "SELECT metrics_raw FROM metric_snapshots WHERE article_id=?1 AND collected_ms=?2",
                params![item.id, s.ms],
                |r| r.get(0),
            )?;
            if existing != s.raw {
                warning = Some("同一采集时刻的指标冲突，保留原快照");
            }
        } else if matches!(action, Action::Skipped) {
            action = Action::Updated;
        }
    } else if item.state != "excerpt" {
        warning = Some("缺少采集时间，未生成互动快照");
    }
    tx.commit()?;
    Ok((action, warning))
}

pub(super) fn save_resync_version(
    db: &mut Connection,
    item: Article,
    collected_ms: i64,
    collected_raw: &str,
    missing_count: usize,
) -> ImportResult<i64> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let previous = detail(&tx, &item.id).optional()?.ok_or("文章不存在")?;
    if !previous.handle.eq_ignore_ascii_case(&item.handle) {
        return Err("原帖与作者或文章 ID 不匹配".into());
    }
    ensure_initial_version(&tx, &item.id)?;
    let version_id = insert_version(&tx, &item, Some((collected_ms, collected_raw)))?;
    write_content(&tx, &item)?;
    tx.execute(
        "UPDATE articles SET current_version_id=?1 WHERE article_id=?2",
        params![version_id, item.id],
    )?;
    tx.execute(
        "UPDATE batch_media SET remaining=?1 WHERE article_id=?2",
        params![i64::try_from(missing_count)?, item.id],
    )?;
    tx.commit()?;
    Ok(version_id)
}

pub fn versions(db: &Connection, data: &Path, id: &str) -> ImportResult<Vec<ArticleVersion>> {
    let current: Option<i64> = db
        .query_row(
            "SELECT current_version_id FROM articles WHERE article_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or("文章不存在")?;
    let mut stmt = db.prepare(
        "SELECT v.version_id, v.collected_ms, v.content_state,
                (SELECT count(*) FROM article_version_blocks b
                 WHERE b.version_id = v.version_id AND b.missing_reason IS NOT NULL),
                v.archive_root, v.relative_dir
         FROM article_versions v
         WHERE v.article_id = ?1
         ORDER BY (v.collected_ms IS NULL) ASC, v.collected_ms DESC, v.version_id DESC",
    )?;
    let managed_root = data.join("采集数据/X");
    let rows = stmt.query_map([id], |r| {
        let version_id: i64 = r.get(0)?;
        let root: String = r.get(4)?;
        let relative: String = r.get(5)?;
        let managed = Path::new(&root) == managed_root;
        let extra = if managed {
            super::repair::extra_count(data, &relative).unwrap_or_default()
        } else {
            0
        };
        Ok(ArticleVersion {
            version_id,
            collected_ms: r.get(1)?,
            is_latest: current == Some(version_id),
            state: r.get(2)?,
            missing: r.get::<_, i64>(3)? + extra,
            managed,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn version_detail(db: &Connection, id: &str, version_id: i64) -> ImportResult<Article> {
    let mut article = db
        .query_row(
            "SELECT article_id,source_url,author_handle,author_name,title,body,excerpt,content_state,
                    published_ms,published_raw,archive_root,relative_dir
             FROM article_versions WHERE article_id=?1 AND version_id=?2",
            params![id, version_id],
            |r| {
                Ok(Article {
                    id: r.get(0)?,
                    url: r.get(1)?,
                    handle: r.get(2)?,
                    author: r.get(3)?,
                    title: r.get(4)?,
                    body: r.get(5)?,
                    excerpt: r.get(6)?,
                    state: r.get(7)?,
                    published_ms: r.get(8)?,
                    published: r.get(9)?,
                    root: r.get(10)?,
                    relative: r.get(11)?,
                    blocks: vec![],
                })
            },
        )
        .optional()?
        .ok_or("找不到对应的文章版本")?;
    let mut stmt = db.prepare(
        "SELECT kind,text_content,relative_file,source_url,missing_reason,format_json
         FROM article_version_blocks WHERE version_id=?1 ORDER BY position",
    )?;
    article.blocks = stmt
        .query_map([version_id], read_block)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(article)
}

pub fn version_cover(db: &Connection, id: &str, version_id: i64) -> ImportResult<Option<Vec<u8>>> {
    let (root, folder): (String, String) = db
        .query_row(
            "SELECT archive_root,relative_dir FROM article_versions
             WHERE article_id=?1 AND version_id=?2",
            params![id, version_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or("找不到对应的文章版本")?;
    let dir = article_dir(&root, &folder)?;
    cover_file(&dir, id)?
        .map(|file| read_image(&dir, &file))
        .transpose()
}

pub fn version_media(
    db: &Connection,
    id: &str,
    version_id: i64,
    position: i64,
) -> ImportResult<Vec<u8>> {
    let (root, folder, file): (String, String, String) = db.query_row(
        "SELECT v.archive_root,v.relative_dir,b.relative_file
         FROM article_versions v JOIN article_version_blocks b USING(version_id)
         WHERE v.article_id=?1 AND v.version_id=?2 AND b.position=?3
           AND b.kind='image' AND b.missing_reason IS NULL",
        params![id, version_id, position],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    read_image(&article_dir(&root, &folder)?, &file)
}

pub fn list(db: &Connection, data: &Path) -> rusqlite::Result<Vec<Row>> {
    let mut stmt = db.prepare("SELECT article_id,author_name,author_handle,title,published_raw,content_state,
        (SELECT count(*) FROM blocks b WHERE b.article_id=i.article_id AND b.missing_reason IS NOT NULL),
        views,likes,bookmarks,replies,reposts,is_favorite,archive_root,relative_dir FROM inbox i
        JOIN (SELECT article_id,archive_root,relative_dir FROM articles) USING(article_id)
        ORDER BY published_ms DESC, article_id")?;
    let rows = stmt.query_map([], |r| {
        let root: String = r.get(13)?;
        let managed = Path::new(&root) == data.join("采集数据/X");
        let extra = if managed {
            super::repair::extra_count(data, &r.get::<_, String>(14)?).unwrap_or_default()
        } else {
            0
        };
        Ok(Row {
            id: r.get(0)?,
            author: r.get(1)?,
            handle: r.get(2)?,
            title: r.get(3)?,
            published: r.get(4)?,
            state: r.get(5)?,
            managed,
            missing: r.get::<_, i64>(6)? + extra,
            views: r.get(7)?,
            likes: r.get(8)?,
            bookmarks: r.get(9)?,
            replies: r.get(10)?,
            reposts: r.get(11)?,
            favorite: r.get(12)?,
        })
    })?;
    rows.collect()
}

pub fn set_favorite(db: &Connection, id: &str, enabled: bool) -> rusqlite::Result<()> {
    if enabled {
        db.execute(
            "INSERT INTO favorites(article_id, saved_ms) VALUES (?1, CAST(unixepoch('subsec') * 1000 AS INTEGER))
             ON CONFLICT(article_id) DO NOTHING", [id])?;
    } else {
        db.execute("DELETE FROM favorites WHERE article_id=?1", [id])?;
    }
    Ok(())
}

pub fn source_url(db: &Connection, id: &str) -> ImportResult<String> {
    let url: String = db.query_row(
        "SELECT source_url FROM articles WHERE article_id=?1",
        [id],
        |r| r.get(0),
    )?;
    Ok(url)
}

pub fn cover(db: &Connection, id: &str) -> ImportResult<Option<Vec<u8>>> {
    let (root, folder): (String, String) = db.query_row(
        "SELECT archive_root,relative_dir FROM articles WHERE article_id=?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let dir = article_dir(&root, &folder)?;
    cover_file(&dir, id)?
        .map(|file| read_image(&dir, &file))
        .transpose()
}

pub fn media(db: &Connection, id: &str, position: i64) -> ImportResult<Vec<u8>> {
    let (root, folder, file): (String, String, String) = db.query_row(
        "SELECT archive_root,relative_dir,relative_file FROM articles JOIN blocks USING(article_id)
         WHERE article_id=?1 AND position=?2 AND kind='image' AND missing_reason IS NULL",
        params![id, position],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    read_image(&article_dir(&root, &folder)?, &file)
}

pub(super) fn article_dir(root: &str, folder: &str) -> ImportResult<PathBuf> {
    let root = Path::new(root);
    if root.canonicalize()? != root {
        return Err("归档根目录已变更".into());
    }
    safe_path(root, folder)
}

const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;

pub(super) fn image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"GIF8") {
        Some("image/gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

pub(super) fn image_file_exists(dir: &Path, file: &str) -> bool {
    let Ok(path) = safe_path(dir, file) else {
        return false;
    };
    let Ok(mut f) = super::video::open_regular(&path) else {
        return false;
    };
    let Ok(meta) = f.metadata() else {
        return false;
    };
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_IMAGE_BYTES {
        return false;
    }
    let mut header = [0u8; 12];
    let mut read = 0;
    while read < header.len() {
        match std::io::Read::read(&mut f, &mut header[read..]) {
            Ok(0) => break,
            Ok(n) => read += n,
            Err(_) => return false,
        }
    }
    image_mime(&header[..read]).is_some()
}

pub(super) fn read_image_with_mime(
    dir: &Path,
    file: &str,
) -> ImportResult<(Vec<u8>, &'static str)> {
    let path = safe_path(dir, file)?;
    let handle = super::video::open_regular(&path).map_err(|_| "图片不可用或大于 32 MiB")?;
    let meta = handle.metadata()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_IMAGE_BYTES {
        return Err("图片不可用或大于 32 MiB".into());
    }
    let mut bytes = Vec::with_capacity(meta.len().min(MAX_IMAGE_BYTES) as usize);
    std::io::Read::read_to_end(
        &mut std::io::Read::take(handle, MAX_IMAGE_BYTES + 1),
        &mut bytes,
    )?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err("图片不可用或大于 32 MiB".into());
    }
    let mime = image_mime(&bytes).ok_or("图片格式不支持或文件已损坏")?;
    Ok((bytes, mime))
}

fn read_image(dir: &Path, file: &str) -> ImportResult<Vec<u8>> {
    read_image_with_mime(dir, file).map(|(bytes, _)| bytes)
}
