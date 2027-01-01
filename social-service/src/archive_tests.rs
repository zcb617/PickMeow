use crate::{
    db,
    models::ImportResult,
    services::archive::{article_service, ArticleService},
};
use serde_json::json;
use social_dao::repositories::archive::test_support as fixture;
use std::{fs, path::Path};

#[test]
fn archive_video_playback_has_no_size_limit_and_rejects_unsafe_files() -> ImportResult<()> {
    use crate::services::archive::video_playback::VideoPlayback;

    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?.join("归档");
    let article = root.join("作者/文章");
    fs::create_dir_all(article.join("视频"))?;
    let data = tmp.path().join("数据库");
    let path = article.join("视频/clip.MP4");
    let mp4 = b"\0\0\0\x18ftypisom\0\0\0\0isommp42";
    fs::write(&path, mp4)?;
    let mut raw = sample("42");
    raw["blocks"][2]["file"] = json!("视频/clip.MP4");
    fs::write(article.join("原始数据.json"), raw.to_string())?;
    assert_eq!(article_service().run(&data, &root, |_| {})?.counts.added, 1);
    let runtime = tokio::runtime::Runtime::new()?;
    let playback = VideoPlayback::default();
    let start = |version, position| {
        runtime.block_on(article_service().start(
            &playback,
            data.clone(),
            "42".to_owned(),
            version,
            position,
        ))
    };
    let read = || -> ImportResult<Vec<u8>> {
        let id = start(None, 2)?;
        let mut video = article_service().open(&playback, &id).unwrap();
        let bytes = runtime.block_on(video.read_chunk(0, video.byte_len()));
        article_service().stop(&playback, &id);
        Ok(bytes?)
    };
    assert_eq!(read()?, mp4);
    let mp4v = b"\0\0\0\x18ftypmp4v\0\0\0\0isommp42";
    fs::write(&path, mp4v)?;
    assert_eq!(read()?, mp4v);
    fs::write(&path, mp4)?;
    assert!(start(None, -1).is_err());
    assert!(start(Some(0), 2).is_err());
    assert!(start(None, 0).is_err());

    let len = 40 * 1024 * 1024;
    let file = fs::OpenOptions::new().write(true).open(&path)?;
    file.set_len(len)?;
    crate::services::sync_settings::save(
        &data,
        crate::models::sync_settings::SyncSettings {
            article_timeout_seconds: 1,
            video_max_mib: 1,
        },
    )?;
    let id = start(None, 2)?;
    let mut video = article_service().open(&playback, &id).unwrap();
    assert_eq!(video.byte_len(), len);
    assert_eq!(runtime.block_on(video.read_chunk(len - 1, len))?, [0]);
    assert!(article_service()
        .video_poster(&data, "42", None, 2)?
        .is_empty());
    #[cfg(target_os = "linux")]
    assert!(article_service()
        .open_video(&data, "42", None, 2)
        .unwrap_err()
        .to_string()
        .contains("无法读取此文件"));
    file.set_len(0)?;
    assert!(runtime.block_on(video.read_chunk(len - 1, len)).is_err());
    article_service().stop(&playback, &id);
    assert!(article_service().open(&playback, &id).is_none());
    assert!(runtime.block_on(video.read_chunk(0, len)).is_err());
    drop(file);
    assert!(read().is_err());
    fs::write(&path, b"\xff\xd8\xff\xd9")?;
    assert!(read().is_err());
    fs::remove_file(&path)?;
    assert!(read().is_err());
    fs::create_dir(&path)?;
    assert!(read().is_err());
    fs::remove_dir(&path)?;

    let outside = tmp.path().join("outside.mp4");
    fs::write(&outside, mp4)?;
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, &path)?;
        assert!(read().is_err());
        fs::remove_file(&path)?;
        fs::remove_dir(article.join("视频"))?;
        let sibling = tmp.path().join("outside");
        fs::create_dir(&sibling)?;
        fs::write(sibling.join("clip.MP4"), mp4)?;
        std::os::unix::fs::symlink(sibling, article.join("视频"))?;
        assert!(read().is_err());
    }

    let db = db::open(&data)?;
    let set_file = |file: &str| {
        db.execute(
            "UPDATE blocks SET relative_file=?1 WHERE article_id='42' AND position=2",
            [file],
        )
    };
    for file in ["../../../outside.mp4", outside.to_str().unwrap()] {
        set_file(file)?;
        assert!(read().is_err());
    }
    fs::write(article.join("clip.jpg"), mp4)?;
    set_file("clip.jpg")?;
    assert!(read().is_err());
    set_file("clip.webm")?;
    let webm = article.join("clip.webm");
    fs::write(&webm, mp4)?;
    assert!(read().is_err());
    fs::write(&webm, b"\x1a\x45\xdf\xa3\x8b\x42\x82\x88matroska")?;
    assert!(read().is_err());
    let mut sample = b"\x1a\x45\xdf\xa3\x87\x42\x82\x84webm".to_vec();
    sample.resize(512, 0);
    fs::write(webm, &sample)?;
    assert_eq!(read()?, sample);
    Ok(())
}

fn one(db: &rusqlite::Connection, sql: &str) -> i64 {
    db.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn sample(id: &str) -> serde_json::Value {
    json!({"kind":"article", "url": format!("https://x.com/sample/status/{id}?s=20"),
        "title":"测试标题", "collected":"2026-12-18T01:00:00+09:00", "complete":true,
        "metrics":{"原始互动":"1 reply, 0 likes, 9 bookmarks, 1,500 views", "转帖":"2K"},
        "blocks":[{"type":"text","text":"本地正文"},{"type":"image","file":"图片/001.png"},
                  {"type":"video","file":null}]})
}

#[test]
fn safe_repeat_updates_and_failure_isolation() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path().join("数据库");
    let root = tmp.path().join("X");
    let dir = root.join("作者/文章");
    let note = root.join("作者/摘录");
    fs::create_dir_all(dir.join("图片"))?;
    fs::create_dir_all(&note)?;
    fs::write(
        note.join("采集摘录.md"),
        "原址：https://x.com/sample/status/22\n仅摘录",
    )?;
    let path = dir.join("原始数据.json");
    let mut raw = sample("1111111111111111112");
    fs::write(&path, raw.to_string())?;
    let run = || article_service().run(&data, &root, |_| {});
    assert_eq!(run()?.counts.added, 2);
    let db = db::open(&data)?;
    assert_eq!(
        one(
            &db,
            "SELECT count(*) FROM blocks WHERE missing_reason IS NOT NULL"
        ),
        2
    );
    assert_eq!(one(&db, "SELECT count(*) FROM inbox WHERE views=1500 AND replies=1 AND likes=0 AND reposts IS NULL"), 1);
    db.execute("INSERT INTO favorites VALUES ('1111111111111111112',1)", [])?;
    assert_eq!(run()?.counts.skipped, 2);
    fs::write(
        dir.join("图片/001.png"),
        include_bytes!("../../desktop/src-tauri/icons/icon.png"),
    )?;
    assert_eq!(run()?.counts.updated, 1);
    assert_eq!(
        article_service().media(&data, "1111111111111111112", 1)?,
        include_bytes!("../../desktop/src-tauri/icons/icon.png")
    );
    raw["metrics"]["原始互动"] = json!("23 views");
    fs::write(&path, raw.to_string())?;
    assert_eq!(run()?.issues.len(), 1);
    assert_eq!(one(&db, "SELECT views FROM metric_snapshots"), 1500);
    raw["collected"] = json!("2026-12-19T00:00:00Z");
    raw["title"] = json!("新标题");
    fs::write(&path, raw.to_string())?;
    assert_eq!(run()?.counts.updated, 1);
    fs::write(&path, sample("1111111111111111112").to_string())?;
    assert_eq!(run()?.counts.skipped, 2);
    assert_eq!(one(&db, "SELECT count(*) FROM metric_snapshots"), 2);
    assert_eq!(
        one(
            &db,
            "SELECT views FROM inbox WHERE is_favorite AND title='新标题'"
        ),
        23
    );
    fs::write(&path, "{")?;
    let report = run()?;
    assert_eq!((report.counts.failed, report.counts.skipped), (1, 1));
    assert!(report.issues[0].contains("原始数据.json"));
    assert_eq!(
        article_service().detail(&data, "1111111111111111112")?.body,
        "本地正文"
    );
    assert_eq!(fs::read_to_string(path)?, "{");
    Ok(())
}

#[test]
fn cover_is_optional_local_and_independent_of_body_positions() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path().join("数据库");
    let root = tmp.path().join("X");
    let dir = root.join("作者/文章");
    fs::create_dir_all(dir.join("图片"))?;
    let path = dir.join("原始数据.json");
    let image = include_bytes!("../../desktop/src-tauri/icons/icon.png");
    fs::write(dir.join("图片/001.png"), image)?;
    let mut raw = sample("42");
    fs::write(&path, raw.to_string())?;
    assert_eq!(article_service().run(&data, &root, |_| {})?.counts.added, 1);
    assert!(article_service().cover(&data, "42")?.is_none());
    assert!(article_service().cover(&data, "99").is_err());

    // Already indexed articles need neither reimport nor a data migration.
    raw["cover"] = json!("封面.png");
    fs::write(&path, raw.to_string())?;
    let file = dir.join("封面.png");
    assert!(article_service().cover(&data, "42").is_err());
    fs::write(&file, b"invalid")?;
    assert!(article_service().cover(&data, "42").is_err());
    fs::write(&file, image)?;
    for _ in 0..2 {
        assert_eq!(
            article_service().cover(&data, "42")?.as_deref(),
            Some(image.as_slice())
        );
    }
    assert_eq!(article_service().detail(&data, "42")?.blocks.len(), 3);
    assert_eq!(article_service().media(&data, "42", 1)?, image);
    assert_eq!(
        one(&db::open(&data)?, "SELECT count(*) FROM metric_snapshots"),
        1
    );

    raw["url"] = json!("https://x.com/sample/status/43");
    fs::write(&path, raw.to_string())?;
    assert!(article_service().cover(&data, "42").is_err());
    raw = sample("42");
    fs::write(root.join("外部.png"), image)?;
    raw["cover"] = json!("../../外部.png");
    fs::write(&path, raw.to_string())?;
    assert!(article_service().cover(&data, "42").is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("外部.png"), dir.join("link"))?;
        raw["cover"] = json!("link");
        fs::write(&path, raw.to_string())?;
        assert!(article_service().cover(&data, "42").is_err());
    }
    assert_eq!(article_service().detail(&data, "42")?.body, "本地正文");
    Ok(())
}

#[test]
fn fallback_and_excerpt_upgrade() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path().join("data");
    let root = tmp.path().join("X");
    let dir = root.join("作者/标题");
    fs::create_dir_all(&dir)?;
    fs::write(
        dir.join("采集摘录.md"),
        "原址：https://x.com/sample/status/42\n仅摘录",
    )?;
    assert_eq!(article_service().run(&data, &root, |_| {})?.counts.added, 1);
    let mut raw = sample("42");
    raw["blocks"] = json!([]);
    let path = dir.join("原始数据.json");
    fs::write(&path, raw.to_string())?;
    fs::write(
        dir.join("原文.md"),
        "# 标题\n正文\n![图](../../外部.png)\n（视频 1 未保存）",
    )?;
    fs::write(
        root.join("外部.png"),
        include_bytes!("../../desktop/src-tauri/icons/icon.png"),
    )?;
    assert_eq!(
        article_service().run(&data, &root, |_| {})?.counts.updated,
        1
    );
    let db = db::open(&data)?;
    assert_eq!(article_service().detail(&data, "42")?.blocks.len(), 3);
    assert!(article_service().media(&data, "42", 1).is_err());
    assert!(fixture::safe_path(&dir, "../../外部.png").is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("外部.png"), dir.join("link"))?;
        assert!(fixture::safe_path(&dir, "link").is_err());
    }
    fs::remove_file(path)?;
    assert_eq!(
        article_service().run(&data, &root, |_| {})?.counts.skipped,
        1
    );
    assert_eq!(
        one(
            &db,
            "SELECT count(*) FROM articles WHERE content_state='full' AND excerpt IS NOT NULL"
        ),
        1
    );
    Ok(())
}

fn search_ids(data: &Path, query: &str) -> ImportResult<Vec<String>> {
    Ok(article_service()
        .search(data, query)?
        .into_iter()
        .map(|hit| hit.id)
        .collect())
}

#[test]
fn search_favorites_and_source() -> ImportResult<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("X");
    let folder = root.join("测试作者/长文");
    fs::create_dir_all(&folder)?;
    fs::write(folder.join("原始数据.json"), sample("42").to_string())?;
    fs::write(
        folder.join("采集摘录.md"),
        "原址：https://x.com/sample/status/42\n补充摘录 50%_完成",
    )?;
    let data = tmp.path().join("data");
    article_service().run(&data, &root, |_| {})?;
    let db = db::open(&data)?;
    assert_eq!(
        search_ids(&data, " 测试作者  @SAMPLE 标题\t正文  补充摘录 ")?,
        ["42"]
    );
    assert_eq!(search_ids(&data, "50%_")?, ["42"]);
    assert!(article_service().search(&data, "正文 50__")?.is_empty());
    assert!(article_service().search(&data, "' OR 1=1 --")?.is_empty());
    assert!(article_service().set_favorite(&data, "404", true).is_err());
    article_service().set_favorite(&data, "42", true)?;
    let saved = one(&db, "SELECT saved_ms FROM favorites");
    assert!(saved > 0);
    article_service().set_favorite(&data, "42", true)?;
    assert_eq!(one(&db, "SELECT saved_ms FROM favorites"), saved);
    drop(db);
    article_service().run(&data, &root, |_| {})?;
    let db = db::open(&data)?;
    assert!(article_service().list(&data)?[0].favorite);
    article_service().set_favorite(&data, "42", false)?;
    article_service().set_favorite(&data, "42", false)?;
    assert!(!article_service().list(&data)?[0].favorite);
    assert_eq!(one(&db, "SELECT bookmarks FROM inbox"), 9);
    assert_eq!(
        article_service().source_url(&data, "42")?,
        "https://x.com/sample/status/42"
    );
    for bad in [
        "file:///tmp/private",
        "https://x.com.invalid/sample/status/42",
        "https://x.com/sample/status/43",
    ] {
        db.execute("UPDATE articles SET source_url=?1", [bad])?;
        assert!(article_service().source_url(&data, "42").is_err());
    }
    Ok(())
}
