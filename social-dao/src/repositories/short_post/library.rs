use super::media::LocalMedia;
use crate::{
    db,
    models::{
        short_post::{ArchivedShortPost, ShortPost},
        ImportResult,
    },
};
use rusqlite::{params, Connection, OptionalExtension};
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
    let mut query =
        tx.prepare("SELECT post_id,payload,favorite_ms IS NOT NULL FROM short_posts")?;
    let mut rows = query.query([])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let mut post: ShortPost = serde_json::from_str(row.get_ref(1)?.as_str()?)?;
        post.id = row.get(0)?;
        result.push(ArchivedShortPost {
            reposters: reposters.remove(&post.id).unwrap_or_default(),
            post,
            favorite: row.get(2)?,
        });
    }
    Ok(result)
}

pub fn set_favorite(data: &Path, id: &str, enabled: bool) -> ImportResult<()> {
    let updated = db::open(data)?.execute(
        "UPDATE short_posts SET favorite_ms=CASE WHEN ?2
            THEN coalesce(favorite_ms,CAST(unixepoch('subsec') * 1000 AS INTEGER)) END
         WHERE post_id=?1",
        params![id, enabled],
    )?;
    if updated == 0 {
        return Err("未找到已归档短文".into());
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::{list_posts, set_favorite};
    use crate::{
        db,
        models::{
            account::{Platform, Profile},
            batch::TaskStatus,
            short_post::{PostAuthor, PostMetrics, ShortPost},
            youtube::{Transcript, Video},
            ImportResult,
        },
        repositories::{account::Accounts, short_post, youtube::Youtube},
    };

    fn post(id: &str) -> ShortPost {
        ShortPost {
            id: id.into(),
            url: format!("https://x.com/example/status/{id}"),
            text: format!("第 {id} 条"),
            published_ms: 20,
            author: PostAuthor {
                handle: "example".into(),
                name: "示例".into(),
                url: None,
            },
            media: vec![],
            metrics: PostMetrics::default(),
            replying_to: None,
            quote: None,
            reposted_by: None,
        }
    }

    #[test]
    fn favorite_marks_only_outer_post_and_survives_refresh_and_restart() -> ImportResult<()> {
        let tmp = tempfile::tempdir()?;
        let data = tmp.path();
        let db = db::open(data)?;
        db.execute_batch("INSERT INTO articles(article_id,source_url,author_handle,author_name,title,body,content_state,archive_root,relative_dir)
          VALUES ('1','https://x.com/example/status/1','@example','示例','旧长文','旧正文','full','/root','example/1');")?;
        let article_favorite = || -> ImportResult<bool> {
            Ok(db.query_row(
                "SELECT is_favorite FROM inbox WHERE article_id='1'",
                [],
                |r| r.get(0),
            )?)
        };
        let repo = Youtube::open(data)?;
        repo.archive(
            &Video {
                id: "1".into(),
                channel_id: "UCone".into(),
                channel_handle_key: None,
                channel_name: "频道".into(),
                title: "同编号视频".into(),
                url: "https://www.youtube.com/watch?v=1".into(),
                published_date: "2026-12-01".into(),
                duration_ms: None,
            },
            &Transcript {
                text: "逐字稿".into(),
                language: None,
                segments: vec![],
            },
            None,
            &[],
        )?;
        let author = Accounts::open(data)?
            .follow(
                &Profile {
                    platform: Platform::X,
                    handle: "example".into(),
                    url: "https://x.com/example".into(),
                },
                "示例",
                "",
                true,
            )?
            .expect("fixture account is new");
        let collect = |outer, with_quote: bool| -> ImportResult<()> {
            let (task, _) = short_post::prepare(
                data,
                0,
                40,
                40,
                ["example".into()],
                short_post::TaskSource::ManualAuthors,
            )?
            .unwrap();
            short_post::begin_author(data, task, author)?;
            let mut posts = vec![outer];
            if with_quote {
                posts.push(post("2"));
            }
            short_post::finish_author(
                data,
                task,
                author,
                41,
                short_post::AuthorOutcome {
                    posts,
                    media: short_post::AuthorMedia::new(data),
                    fetch_error: None,
                    detail_error: None,
                },
            )?;
            short_post::finish(data, task, TaskStatus::Success, 42, None)
        };
        let mut outer = post("1");
        let mut quoted = post("2");
        quoted.quote = Some(Box::new(post("3")));
        outer.quote = Some(Box::new(quoted));
        collect(outer.clone(), true)?;
        assert!(list_posts(data)?.iter().all(|p| !p.favorite));
        assert!(set_favorite(data, "3", true).is_err());
        assert!(set_favorite(data, "3", false).is_err());
        set_favorite(data, "1", true)?;
        set_favorite(data, "1", true)?;
        assert!(!article_favorite()?);
        assert_eq!(repo.favorite_count()?, 0);
        db.execute("INSERT INTO favorites VALUES ('1',51)", [])?;
        repo.set_favorite("1", true)?;
        outer.metrics.likes = Some(12);
        collect(outer, false)?;
        drop(db::startup(data)?);
        let posts = list_posts(data)?;
        let stored = posts.iter().find(|p| p.post.id == "1").unwrap();
        assert!(stored.favorite);
        assert_eq!(stored.post.metrics.likes, Some(12));
        assert_eq!(stored.post.quote.as_ref().unwrap().id, "2");
        assert_eq!(posts.iter().filter(|p| p.favorite).count(), 1);
        set_favorite(data, "1", false)?;
        set_favorite(data, "1", false)?;
        assert_eq!(list_posts(data)?.len(), 2);
        assert!(list_posts(data)?.iter().all(|p| !p.favorite));
        assert!(article_favorite()?);
        assert_eq!(repo.favorite_count()?, 1);
        Ok(())
    }
}
