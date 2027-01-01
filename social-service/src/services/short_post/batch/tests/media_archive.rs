use super::*;
use crate::{platforms::x::short_post::media as x_media, services::short_post::library};
use std::{cell::RefCell, fs, path::PathBuf};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\noriginal image";
const JPEG: &[u8] = b"\xff\xd8\xffvideo cover";
const MP4: &[u8] = b"\0\0\0\x14ftypvideo";
const GIF_VIDEO: &[u8] = b"\x1a\x45\xdf\xa3animated video";
const PHOTO: &str = "https://pbs.twimg.com/media/photo?format=png&name=orig";
const VIDEO: &str = "https://video.twimg.com/example.mp4";
const COVER: &str = "https://pbs.twimg.com/ext_tw_video_thumb/example.jpg";
const ANIMATED: &str = "https://video.twimg.com/example.webm";

fn photo() -> PostMedia {
    PostMedia {
        kind: "photo".into(),
        url: Some("https://pbs.twimg.com/media/photo?format=png&name=small".into()),
        thumbnail_url: None,
        width: None,
        height: None,
        duration: None,
    }
}

fn archive_dir(data: &Path, id: &str) -> PathBuf {
    data.join("采集数据/X短文").join(id)
}

async fn no_online(_: PostMedia, _: bool) -> ImportResult<Vec<u8>> {
    panic!("expected a local read")
}

#[tokio::test]
async fn scheduled_short_post_media_downloads_once_and_reads_only_top_level_offline(
) -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    follow(data, "First")?;
    follow(data, "Second")?;
    let service = fake(data, |request| {
        let mut original = post("100");
        original.media.insert(0, photo());
        let mut gif = original.media[1].clone();
        gif.kind = "animated_gif".into();
        gif.url = Some(ANIMATED.into());
        gif.thumbnail_url = None;
        original.media.push(gif);
        let mut quote = post("99");
        quote.quote = Some(Box::new(post("98")));
        original.quote = Some(Box::new(quote));
        original.reposted_by = Some(author(&request.handle));
        collected(vec![original.clone(), original])
    });

    service.collect("First", FetchScope::Count(2)).await?;
    assert!(short_post_service().list_posts(data)?.is_empty());
    assert!(!data.join("采集数据").exists());

    let downloads = RefCell::new(vec![]);
    let download = |record, preview| {
        let downloads = &downloads;
        async move {
            // A real writer can acquire an immediate transaction while the file downloads.
            db::open(data)?.execute_batch("BEGIN IMMEDIATE; COMMIT;")?;
            let source = x_media::source(&record, preview).unwrap();
            let bytes = match source.url.as_str() {
                PHOTO => PNG,
                VIDEO => MP4,
                COVER => JPEG,
                ANIMATED => GIF_VIDEO,
                other => panic!("unexpected download: {other}"),
            };
            downloads.borrow_mut().push(source.url);
            Ok(bytes.to_vec())
        }
    };
    for (start, end) in [(1_000, 2_000), (2_000, 3_000)] {
        execute_with(
            data,
            prepare(data, start, end)?.unwrap(),
            &service,
            download,
            || {},
        )
        .await?;
    }
    assert_eq!(*downloads.borrow(), [PHOTO, VIDEO, COVER, ANIMATED]);
    let entries: Vec<_> = fs::read_dir(archive_dir(data, "100"))?.collect::<Result<Vec<_>, _>>()?;
    assert_eq!(entries.len(), 4);
    assert!(entries
        .iter()
        .all(|entry| entry.file_type().unwrap().is_file()));
    assert!(!archive_dir(data, "99").exists());
    assert!(!archive_dir(data, "98").exists());
    let task = short_post_service().history(data, true)?.pop().unwrap();
    assert_eq!((task.success, task.added), (2, 0));
    assert!(short_post_service()
        .details(data, task.id)?
        .iter()
        .all(|row| row.error.is_none()));
    for (position, preview, expected) in [
        (0, false, PNG),
        (0, true, PNG),
        (1, false, MP4),
        (1, true, JPEG),
        (2, false, GIF_VIDEO),
    ] {
        assert_eq!(
            library::read_media_with(data.into(), "100".into(), 0, position, preview, no_online)
                .await?,
            expected
        );
    }
    for depth in [1, 2] {
        // These quotes even share the archived video URL. Their bytes still come from online.
        assert_eq!(
            library::read_media_with(
                data.into(),
                "100".into(),
                depth,
                0,
                false,
                |record, preview| async move {
                    assert!(!preview);
                    assert_eq!(record.url.as_deref(), Some(VIDEO));
                    Ok(b"online quote".to_vec())
                }
            )
            .await?,
            b"online quote"
        );
    }
    assert_eq!(fs::read_dir(archive_dir(data, "100"))?.count(), 4);
    let original = entries
        .iter()
        .find(|entry| entry.path().extension().is_some_and(|ext| ext == "png"))
        .unwrap();
    fs::remove_file(original.path())?;
    execute_with(
        data,
        prepare(data, 3_000, 4_000)?.unwrap(),
        &service,
        download,
        || {},
    )
    .await?;
    assert_eq!(
        downloads.into_inner(),
        [PHOTO, VIDEO, COVER, ANIMATED, PHOTO]
    );
    assert_eq!(fs::read_dir(archive_dir(data, "100"))?.count(), 4);
    assert_eq!(
        library::read_media_with(data.into(), "100".into(), 0, 0, true, no_online).await?,
        PNG
    );
    Ok(())
}

#[tokio::test]
async fn scheduled_short_post_missing_media_reports_detail_without_failing_successful_fetch(
) -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    follow(data, "Complete")?;
    follow(data, "Partial")?;
    let service = fake(data, |request| match request.handle.as_str() {
        "Complete" => collected(vec![post("100"), post("100")]),
        "Partial" => Box::pin(async {
            Ok(FetchResult {
                posts: vec![post("200")],
                warning: Some("获取后页失败".into()),
            })
        }),
        handle => panic!("unexpected author {handle}"),
    });
    let downloads = RefCell::new(Vec::new());
    let download = |_, preview| {
        let downloads = &downloads;
        async move {
            downloads.borrow_mut().push(preview);
            if preview {
                Ok(JPEG.to_vec())
            } else {
                Err("模拟 CDN 读取失败".into())
            }
        }
    };
    execute_with(
        data,
        prepare(data, 1_000, 2_000)?.unwrap(),
        &service,
        download,
        || {},
    )
    .await?;
    assert_eq!(downloads.into_inner(), [false, true, false, true]);
    let task = short_post_service().history(data, true)?.pop().unwrap();
    assert_eq!(
        (task.status, task.success, task.failed, task.added),
        (TaskStatus::Partial, 1, 1, 2)
    );
    let authors = short_post_service().details(data, task.id)?;
    assert_eq!(authors[0].status, Some(TaskStatus::Success));
    let warning = "短文媒体缺件 1 项：模拟 CDN 读取失败（1 项）";
    assert_eq!(authors[0].error.as_deref(), Some(warning));
    assert_eq!(authors[1].status, Some(TaskStatus::Failed));
    assert_eq!(
        authors[1].error.as_deref(),
        Some(format!("获取后页失败；{warning}").as_str())
    );
    assert_eq!(checkpoint(data, "Complete")?, (1_000, Some(2_000), None));
    assert_eq!(
        checkpoint(data, "Partial")?,
        (1_000, None, Some("获取后页失败".into()))
    );
    for id in ["100", "200"] {
        assert_eq!(
            library::read_media_with(data.into(), id.into(), 0, 0, true, no_online).await?,
            JPEG
        );
        assert!(library::read_media_with(
            data.into(),
            id.into(),
            0,
            0,
            false,
            |record, preview| async move {
                assert_eq!(record.url.as_deref(), Some(VIDEO));
                assert!(!preview);
                Err("模拟仍然离线".into())
            }
        )
        .await
        .is_err());
    }
    Ok(())
}

fn seed_post(data: &Path, id: &str, mapping: serde_json::Value) -> ImportResult<()> {
    let mut payload = serde_json::to_value(post(id))?;
    if !mapping.is_null() {
        payload["local_media"] = mapping;
    }
    db::open(data)?.execute(
        "INSERT OR REPLACE INTO short_posts(post_id,payload) VALUES(?1,?2)",
        rusqlite::params![id, payload.to_string()],
    )?;
    Ok(())
}

#[test]
fn recovery_removes_only_uncommitted_files_and_preserves_completed_media() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let mut media = store::AuthorMedia::new(data);
    for id in ["100", "200"] {
        let source = x_media::source(&post(id).media[0], false).unwrap();
        media.save(id, source, MP4)?;
    }
    let path = |id| -> ImportResult<PathBuf> {
        Ok(fs::read_dir(archive_dir(data, id))?.next().unwrap()?.path())
    };
    let saved = path("100")?;
    let orphan = path("200")?;
    seed_post(
        data,
        "100",
        serde_json::json!({(VIDEO): saved.file_name().unwrap().to_str().unwrap()}),
    )?;
    let pending = data.join("采集数据/X短文/.pending");
    fs::write(pending.join(".part-interrupted"), b"unfinished")?;
    let other = archive_dir(data, "200").join("media-other.mp4");
    fs::write(&other, MP4)?;
    // Simulate startup before the dropped process could run any destructors.
    short_post_service().recover(data)?;
    short_post_service().recover(data)?;
    assert_eq!(fs::read_dir(pending)?.count(), 0);
    assert_eq!(fs::read(saved)?, MP4);
    assert!(!orphan.exists());
    assert_eq!(fs::read(other)?, MP4);
    Ok(())
}

async fn assert_online(data: &Path, id: &str) -> ImportResult<()> {
    let bytes = library::read_media_with(
        data.into(),
        id.into(),
        0,
        0,
        false,
        |record, _| async move {
            assert_eq!(record.url.as_deref(), Some(VIDEO));
            Ok(b"online".to_vec())
        },
    )
    .await?;
    assert_eq!(bytes, b"online");
    Ok(())
}

#[tokio::test]
async fn short_post_library_rejects_wrong_source_paths_formats_and_sizes_but_falls_back(
) -> ImportResult<()> {
    use serde_json::json;
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let post_dir = archive_dir(data, "100");
    fs::create_dir_all(&post_dir)?;
    fs::write(post_dir.join("media-good.mp4"), MP4)?;
    fs::write(post_dir.join("media-wrong.mp4"), PNG)?;
    fs::write(post_dir.join("media-wrong.png"), MP4)?;
    fs::write(post_dir.join("media-empty.mp4"), [])?;
    fs::write(post_dir.join("media-large.mp4"), MP4)?;
    fs::OpenOptions::new()
        .write(true)
        .open(post_dir.join("media-large.mp4"))?
        .set_len(32 * 1024 * 1024 + 1)?;
    for mapping in [
        json!(null),
        json!("malformed mapping"),
        json!({"https://video.twimg.com/other.mp4":"media-good.mp4"}),
        json!({(VIDEO):"../media-good.mp4"}),
        json!({(VIDEO):"media-../media-good.mp4"}),
        json!({(VIDEO):post_dir.join("media-good.mp4")}),
        json!({(VIDEO):"media-wrong.mp4"}),
        json!({(VIDEO):"media-wrong.png"}),
        json!({(VIDEO):"media-empty.mp4"}),
        json!({(VIDEO):"media-large.mp4"}),
        json!({(VIDEO):"media-missing.mp4"}),
    ] {
        seed_post(data, "100", mapping)?;
        assert_online(data, "100").await?;
    }
    seed_post(data, "../100", json!({(VIDEO):"media-good.mp4"}))?;
    assert_online(data, "../100").await?;
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn short_post_repository_will_not_read_or_write_through_media_symlinks() -> ImportResult<()> {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let outside = tempfile::tempdir()?;
    let post_dir = archive_dir(data, "100");
    fs::create_dir_all(&post_dir)?;
    fs::write(outside.path().join("media-outside.mp4"), MP4)?;
    symlink(
        outside.path().join("media-outside.mp4"),
        post_dir.join("media-file.mp4"),
    )?;
    seed_post(data, "100", serde_json::json!({(VIDEO):"media-file.mp4"}))?;
    assert_online(data, "100").await?;

    fs::remove_file(post_dir.join("media-file.mp4"))?;
    fs::remove_dir(&post_dir)?;
    symlink(outside.path(), &post_dir)?;
    seed_post(
        data,
        "100",
        serde_json::json!({(VIDEO):"media-outside.mp4"}),
    )?;
    assert_online(data, "100").await?;
    follow(data, "Example")?;
    let service = fake(data, |_| collected(vec![post("100")]));
    execute_with(
        data,
        prepare(data, 1_000, 2_000)?.unwrap(),
        &service,
        fake_download,
        || {},
    )
    .await?;
    assert_eq!(fs::read_dir(outside.path())?.count(), 1);
    let task = short_post_service().history(data, true)?.pop().unwrap();
    assert_eq!(task.status, TaskStatus::Success);
    assert_eq!(
        short_post_service().details(data, task.id)?[0]
            .error
            .as_deref(),
        Some("短文媒体缺件 2 项：无法保存短文媒体文件（2 项）")
    );
    assert_eq!(checkpoint(data, "Example")?, (1_000, Some(2_000), None));
    Ok(())
}
