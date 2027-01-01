use super::{parse, search, store, video, Library};
use crate::models::{api, archive::VideoFormat, ImportResult};
use chrono::{DateTime, SecondsFormat};
use rusqlite::{params, OptionalExtension, Row};

#[cfg(feature = "test-support")]
pub fn seed_api_fixture(data: &std::path::Path) -> ImportResult<()> {
    const SAMPLE_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15\xc4\x89\x00\x00\x00\nIDATx\x9cc\x00\x01\x00\x00\x05\x00\x01\r\n-\xb4\x00\x00\x00\x00IEND\xaeB`\x82";
    const SAMPLE_JPEG: &[u8] =
        b"\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00\xff\xd9";
    const SAMPLE_MP4: &[u8] = b"\0\0\0\x18ftypisom\0\0\0\0isommp42tail!";
    let lib = Library::open(data)?;
    seed_archive(&lib.0)?;
    let root = data.join("secret-root");
    let dir = root.join("secret");
    std::fs::create_dir_all(&dir)?;
    let root = root.canonicalize()?;
    std::fs::write(
        dir.join("原始数据.json"),
        r#"{"url":"https://x.com/Alice/status/1","cover":"secret-cover.png"}"#,
    )?;
    std::fs::write(dir.join("secret-cover.png"), SAMPLE_PNG)?;
    std::fs::write(dir.join("secret.jpg"), SAMPLE_JPEG)?;
    std::fs::write(dir.join("secret-video.mp4"), SAMPLE_MP4)?;
    let root_text = root.to_str().ok_or("测试目录不是有效 UTF-8")?;
    lib.0.execute(
        "UPDATE articles SET archive_root=?1 WHERE article_id='1'",
        [root_text],
    )?;
    lib.0.execute(
        "UPDATE article_versions SET archive_root=?1 WHERE article_id='1'",
        [root_text],
    )?;
    lib.0.execute(
        "INSERT INTO blocks(article_id,position,kind,text_content,relative_file,source_url,missing_reason)
         VALUES ('1',3,'image',NULL,NULL,NULL,'secret-missing'),
                ('1',4,'video',NULL,'secret-video.mp4',NULL,NULL)",
        [],
    )?;
    Ok(())
}
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn seed_archive(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    db.execute_batch("INSERT INTO followed_accounts(platform,handle,handle_key,display_name,profile_url,is_following,collection_enabled) VALUES ('x','Alice','alice','小明','https://x.com/Alice',1,1),('x','Jack','jack','Jack','https://x.com/Jack',1,0),('youtube','Alice','alice','Other','https://youtube.com/@Alice',1,0);
 INSERT INTO articles VALUES
 ('1','https://x.com/Alice/status/1','@Alice','小明','Rust 最新','新正文','摘要','full',1000,NULL,'/private','secret',NULL),
 ('2','https://x.com/Bob/status/2','Bob','小王','文二','','预览','excerpt',2000,NULL,'/private','secret',NULL),
 ('3','https://x.com/Bob/status/3','Bob','小王','文三','回退正文',NULL,'unverified',NULL,NULL,'/private','secret',NULL),
 ('4','https://x.com/Alice/status/4','Alice','小明','文四','文本',NULL,'full',3000,NULL,'/private','secret',NULL);
 INSERT INTO article_versions SELECT 1,article_id,10,NULL,source_url,author_handle,author_name,'旧标题','旧正文',excerpt,content_state,published_ms,NULL,archive_root,relative_dir FROM articles WHERE article_id='1';
 INSERT INTO article_versions SELECT 2,article_id,20,NULL,source_url,author_handle,author_name,title,body,excerpt,content_state,published_ms,NULL,archive_root,relative_dir FROM articles WHERE article_id='1';
 UPDATE articles SET current_version_id=2 WHERE article_id='1';
 INSERT INTO blocks(article_id,position,kind,text_content,relative_file,source_url,missing_reason) VALUES ('1',0,'text','新正文',NULL,NULL,NULL),('1',1,'image',NULL,'secret.jpg',NULL,NULL),('1',2,'video',NULL,NULL,NULL,'secret');
 INSERT INTO favorites VALUES('1',999);
 INSERT INTO metric_snapshots(article_id,collected_ms,collected_raw,views,likes,bookmarks,replies,reposts,metrics_raw) VALUES('1',100,'old',999,999,999,999,999,'{}'),('1',200,'new',11,12,13,14,15,'{}'),('2',300,'second',0,0,0,0,0,'{}'),('4',400,'unknown',NULL,NULL,NULL,NULL,NULL,'{}');
 INSERT INTO manual_tasks VALUES(1,100,'article','Alice','1','success','完成',NULL);")
}
fn timestamp(ms: Option<i64>) -> Option<String> {
    ms.and_then(DateTime::from_timestamp_millis)
        .map(|t| t.to_rfc3339_opts(SecondsFormat::AutoSi, true))
}
fn summary(r: &Row) -> rusqlite::Result<api::ArticleSummary> {
    let published_ms = r.get(7)?;
    let url: String = r.get(1)?;
    Ok(api::ArticleSummary {
        id: r.get(0)?,
        source_url: if url.starts_with("https://") || url.starts_with("http://") {
            url
        } else {
            String::new()
        },
        author: r.get(2)?,
        handle: r.get(3)?,
        title: r.get(4)?,
        excerpt: r.get(5)?,
        state: r.get(6)?,
        published_ms,
        published: timestamp(published_ms),
        favorite: r.get(8)?,
    })
}
const FIELDS: &str = "i.article_id, a.source_url, i.author_name, '@'||ltrim(i.author_handle,'@'),
    i.title, a.excerpt, i.content_state, i.published_ms, i.is_favorite";
type VideoProbeCandidate = (usize, VideoFormat, Vec<u8>);
type CurrentContent = (
    api::ArticleSummary,
    Option<i64>,
    String,
    Option<bool>,
    Vec<api::PublicBlock>,
    Vec<VideoProbeCandidate>,
);
impl Library {
    pub fn authors(&self, q: &api::AuthorQuery) -> ImportResult<Vec<api::AuthorSummary>> {
        // The archive currently contains X articles only. Never associate a same-name YouTube follow.
        let mut stmt = self.0.prepare(
            "WITH ranked AS (
                SELECT lower(ltrim(author_handle,'@')) AS key, ltrim(author_handle,'@') AS handle,
                       author_name, count(*) OVER author AS n, published_ms AS latest,
                       row_number() OVER (author ORDER BY published_ms DESC, article_id DESC) AS rank
                  FROM articles WINDOW author AS (PARTITION BY lower(ltrim(author_handle,'@')))
             ), archived AS (SELECT * FROM ranked WHERE rank=1), short_ranked AS (
                SELECT lower(ltrim(json_extract(payload,'$.author.handle'),'@')) AS key,
                    ltrim(json_extract(payload,'$.author.handle'),'@') AS handle,
                    json_extract(payload,'$.author.name') AS author_name,
                    count(*) OVER author AS n,
                    row_number() OVER (author ORDER BY json_extract(payload,'$.published_ms') DESC,post_id DESC) AS rank
                FROM short_posts WINDOW author AS (PARTITION BY lower(ltrim(json_extract(payload,'$.author.handle'),'@')))
             ), shorts AS (SELECT * FROM short_ranked WHERE rank=1), content AS (
                SELECT a.key,a.handle,a.author_name,a.n,a.latest,coalesce(s.n,0) AS short_n
                FROM archived a LEFT JOIN shorts s ON s.key=a.key
                UNION ALL
                SELECT s.key,s.handle,s.author_name,0,NULL,s.n FROM shorts s
                WHERE ?3 AND NOT EXISTS(SELECT 1 FROM archived a WHERE a.key=s.key)
             ), combined AS (
                SELECT 'x' platform, a.handle, a.author_name, coalesce(f.is_following,0), a.n, a.latest,a.short_n
                  FROM content a LEFT JOIN followed_accounts f
                    ON f.platform='x' AND ltrim(f.handle_key,'@')=a.key
                  WHERE NOT ?1 OR a.n>0 OR (?3 AND a.short_n>0)
                UNION ALL
                SELECT platform,ltrim(handle,'@'),display_name,1,0,NULL,
                    CASE WHEN platform='x' THEN coalesce((SELECT n FROM shorts WHERE key=ltrim(f.handle_key,'@')),0) ELSE 0 END
                FROM followed_accounts f
                 WHERE NOT ?1 AND is_following AND (platform!='x' OR NOT EXISTS(
                    SELECT 1 FROM content WHERE key=ltrim(f.handle_key,'@')))
             ) SELECT * FROM combined
                WHERE instr(lower(handle),lower(?2)) OR instr(lower(author_name),lower(?2))
                ORDER BY n DESC,latest DESC,platform,handle",
        )?;
        let rows = stmt.query_map(
            params![
                q.only_with_content.or(q.only_with_articles).unwrap_or(true),
                q.q.as_deref()
                    .unwrap_or_default()
                    .trim()
                    .trim_start_matches('@'),
                q.only_with_content.is_some()
            ],
            |r| {
                let latest_published_ms = r.get(5)?;
                Ok(api::AuthorSummary {
                    platform: r.get(0)?,
                    handle: format!("@{}", r.get::<_, String>(1)?),
                    author: r.get(2)?,
                    following: r.get(3)?,
                    article_count: r.get(4)?,
                    short_post_count: r.get(6)?,
                    latest_published_ms,
                    latest_published: timestamp(latest_published_ms),
                })
            },
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub fn query_articles(
        &mut self,
        q: &api::ArticleQuery,
        from: Option<i64>,
        to: Option<i64>,
    ) -> ImportResult<api::ArticlePage> {
        let db = self.0.transaction()?;
        let authors: Vec<_> = q
            .author
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().trim_start_matches('@'))
            .filter(|s| !s.is_empty())
            .collect();
        let hits = if let Some(term) = q.q.as_deref().filter(|s| !s.trim().is_empty()) {
            let ids: Vec<_> = search::search(&db, term)?
                .into_iter()
                .map(|h| h.id)
                .collect();
            Some(serde_json::to_string(&ids)?)
        } else {
            None
        };
        let filter="FROM inbox i JOIN articles a USING(article_id)
 WHERE (?1 IS NULL OR i.article_id IN (SELECT value FROM json_each(?1)))
 AND (?2 IS NULL OR EXISTS(SELECT 1 FROM json_each(?2) WHERE lower(ltrim(i.author_handle,'@'))=lower(value) OR instr(lower(i.author_name),lower(value))))
 AND (?3 IS NULL OR i.published_ms>=?3) AND (?4 IS NULL OR i.published_ms<=?4)
 AND (?5 IS NULL OR instr(lower(i.title),lower(?5))) AND (?6 IS NULL OR i.content_state=?6) AND (?7 IS NULL OR i.is_favorite=?7)
 AND (?8 IS NULL OR i.views>=?8) AND (?9 IS NULL OR i.likes>=?9) AND (?10 IS NULL OR i.bookmarks>=?10) AND (?11 IS NULL OR i.replies>=?11) AND (?12 IS NULL OR i.reposts>=?12)";
        let values = params![
            hits,
            (!authors.is_empty())
                .then(|| serde_json::to_string(&authors))
                .transpose()?,
            from,
            to,
            q.title,
            q.state,
            q.favorite,
            q.min_views,
            q.min_likes,
            q.min_bookmarks,
            q.min_replies,
            q.min_reposts
        ];
        let total = db.query_row(&format!("SELECT count(*) {filter}"), values, |r| r.get(0))?;
        let sort = match q.sort.as_deref() {
            Some("views") => "views",
            Some("likes") => "likes",
            Some("bookmarks") => "bookmarks",
            Some("replies") => "replies",
            Some("reposts") => "reposts",
            _ => "published_ms",
        };
        let order = if q.order.as_deref() == Some("asc") {
            "ASC"
        } else {
            "DESC"
        };
        let limit = q.limit.unwrap_or(20);
        let offset = q.offset.unwrap_or(0);
        let items = db
            .prepare(&format!(
                "SELECT {FIELDS} {filter}
             ORDER BY i.{sort} {order} NULLS LAST, i.published_ms DESC, i.article_id DESC
             LIMIT {limit} OFFSET {offset}"
            ))?
            .query_map(values, summary)?
            .collect::<rusqlite::Result<_>>()?;
        db.commit()?;
        Ok(api::ArticlePage {
            total,
            limit,
            offset,
            items,
        })
    }
    pub fn current_content(&mut self, id: &str) -> ImportResult<Option<CurrentContent>> {
        let db = self.0.transaction()?;
        let metadata = db
            .query_row(
                &format!(
            "SELECT {FIELDS},v.collected_ms,a.body,a.archive_root,a.relative_dir
             FROM inbox i JOIN articles a USING(article_id)
             LEFT JOIN article_versions v ON v.version_id=a.current_version_id WHERE i.article_id=?"
        ),
                [id],
                |r| {
                    Ok((
                        summary(r)?,
                        r.get(9)?,
                        r.get(10)?,
                        r.get::<_, String>(11)?,
                        r.get::<_, String>(12)?,
                    ))
                },
            )
            .optional()?;
        let Some((article, collected, body, root, folder)) = metadata else {
            return Ok(None);
        };
        let dir = store::article_dir(&root, &folder).ok();
        let cover = dir.as_deref().and_then(|d| {
            parse::cover_file(d, id)
                .ok()
                .flatten()
                .map(|file| store::image_file_exists(d, &file))
        });
        let mut video_candidates = Vec::new();
        let blocks = db
            .prepare(
                "SELECT position,kind,CASE WHEN kind='text' THEN text_content END,relative_file,missing_reason
             FROM blocks WHERE article_id=? ORDER BY position",
            )?
            .query_map([id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .enumerate()
            .map(|(index, (position, kind, text, relative_file, missing_reason))| {
                let available = match kind.as_str() {
                    "image" => Some(
                        missing_reason.is_none()
                            && relative_file.as_deref().is_some_and(|file| {
                                dir.as_deref()
                                    .is_some_and(|d| store::image_file_exists(d, file))
                            }),
                    ),
                    "video" => {
                        if missing_reason.is_none() {
                            if let Some((format, header)) = relative_file
                                .as_deref()
                                .and_then(|file| video::probe_video_header(&root, &folder, file))
                            {
                                video_candidates.push((index, format, header));
                            }
                        }
                        Some(false)
                    }
                    _ => None,
                };
                api::PublicBlock {
                    position,
                    kind,
                    text,
                    available,
                }
            })
            .collect();
        db.commit()?;
        Ok(Some((
            article,
            collected,
            body,
            cover,
            blocks,
            video_candidates,
        )))
    }
    pub fn external_cover(&self, id: &str) -> api::QueryResult<api::ArticleImage> {
        let row: Option<(String, String)> = self
            .0
            .query_row(
                "SELECT archive_root,relative_dir FROM articles WHERE article_id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|_| api::QueryError::Internal)?;
        let Some((root, folder)) = row else {
            return Err(api::QueryError::NotFound);
        };
        let dir = store::article_dir(&root, &folder)
            .map_err(|_| api::QueryError::MediaNotFound("文章无可用封面图"))?;
        let file = parse::cover_file(&dir, id)
            .ok()
            .flatten()
            .ok_or(api::QueryError::MediaNotFound("文章无可用封面图"))?;
        let (bytes, mime_type) = store::read_image_with_mime(&dir, &file)
            .map_err(|_| api::QueryError::MediaNotFound("文章无可用封面图"))?;
        Ok(api::ArticleImage {
            article_id: id.to_owned(),
            kind: api::ArticleImageKind::Cover,
            position: None,
            mime_type,
            bytes,
        })
    }
    pub fn external_image(&self, id: &str, position: i64) -> api::QueryResult<api::ArticleImage> {
        let exists: Option<i64> = self
            .0
            .query_row("SELECT 1 FROM articles WHERE article_id=?1", [id], |r| {
                r.get(0)
            })
            .optional()
            .map_err(|_| api::QueryError::Internal)?;
        if exists.is_none() {
            return Err(api::QueryError::NotFound);
        }
        let row: Option<(String, String, Option<String>, Option<String>)> = self
            .0
            .query_row(
                "SELECT a.archive_root,a.relative_dir,b.relative_file,b.missing_reason
                 FROM articles a JOIN blocks b USING(article_id)
                 WHERE a.article_id=?1 AND b.position=?2 AND b.kind='image'",
                params![id, position],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(|_| api::QueryError::Internal)?;
        let Some((root, folder, Some(file), None)) = row else {
            return Err(api::QueryError::MediaNotFound("图片不存在或未归档"));
        };
        let dir = store::article_dir(&root, &folder)
            .map_err(|_| api::QueryError::MediaNotFound("图片不存在或未归档"))?;
        let (bytes, mime_type) = store::read_image_with_mime(&dir, &file)
            .map_err(|_| api::QueryError::MediaNotFound("图片不存在或未归档"))?;
        Ok(api::ArticleImage {
            article_id: id.to_owned(),
            kind: api::ArticleImageKind::Block,
            position: Some(position),
            mime_type,
            bytes,
        })
    }
    pub fn external_video(&self, id: &str, position: i64) -> api::QueryResult<super::VideoFile> {
        let exists: Option<i64> = self
            .0
            .query_row("SELECT 1 FROM articles WHERE article_id=?1", [id], |r| {
                r.get(0)
            })
            .optional()
            .map_err(|_| api::QueryError::Internal)?;
        if exists.is_none() {
            return Err(api::QueryError::NotFound);
        }
        let row: Option<(String, String, Option<String>, Option<String>)> = self
            .0
            .query_row(
                "SELECT a.archive_root,a.relative_dir,b.relative_file,b.missing_reason
                 FROM articles a JOIN blocks b USING(article_id)
                 WHERE a.article_id=?1 AND b.position=?2 AND b.kind='video'",
                params![id, position],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(|_| api::QueryError::Internal)?;
        let Some((root, folder, Some(file), None)) = row else {
            return Err(api::QueryError::MediaNotFound("视频不存在或未归档"));
        };
        video::open_path(&root, &folder, &file)
            .map_err(|_| api::QueryError::MediaNotFound("视频不存在或未归档"))
    }
    pub fn latest_metrics(&self, ids: &[String]) -> ImportResult<Vec<api::ArticleMetricsEntry>> {
        let mut stmt = self.0.prepare(
            "SELECT j.value,i.article_id IS NOT NULL,i.collected_ms,s.collected_raw,
                    i.views,i.likes,i.bookmarks,i.replies,i.reposts
             FROM json_each(?) j LEFT JOIN inbox i ON i.article_id=j.value
             LEFT JOIN metric_snapshots s ON s.article_id=i.article_id AND s.collected_ms=i.collected_ms
             ORDER BY j.key",
        )?;
        let rows = stmt.query_map([serde_json::to_string(ids)?], |r| {
            let metrics = if let Some(collected_ms) = r.get(2)? {
                Some(api::ArticleLatestMetrics {
                    article_id: r.get(0)?,
                    collected_ms,
                    collected_raw: r.get(3)?,
                    views: r.get(4)?,
                    likes: r.get(5)?,
                    bookmarks: r.get(6)?,
                    replies: r.get(7)?,
                    reposts: r.get(8)?,
                })
            } else {
                None
            };
            Ok(api::ArticleMetricsEntry {
                article_id: r.get(0)?,
                found: r.get(1)?,
                metrics,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
