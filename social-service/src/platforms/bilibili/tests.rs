use super::*;

#[test]
fn profile_normalization_rejects_non_uid_and_nonstandard_authorities() {
    for tail in ["", "/", "/video", "/upload/video?from=page"] {
        assert_eq!(
            profile(&format!("https://space.bilibili.com/123{tail}")).unwrap(),
            ("123".into(), "https://space.bilibili.com/123".into())
        );
    }
    for input in [
        "https://space.bilibili.com/0",
        "https://space.bilibili.com/0123",
        "https://space.bilibili.com/abc",
        "https://user:secret@space.bilibili.com/123",
        "https://space.bilibili.com:8443/123",
        "http://space.bilibili.com/123",
    ] {
        assert!(profile(input).is_err(), "{input}");
    }
}

#[test]
fn video_links_accept_only_ordinary_posts_and_positive_parts() {
    for host in ["bilibili.com", "www.bilibili.com", "m.bilibili.com"] {
        for id in ["BV0000000001", "av9395615"] {
            let link = parse_video_link(&format!(
                "https://{host}/video/{id}/?p=3&t=123&secret=ignored"
            ))
            .unwrap();
            assert_eq!(link.part, Some(3));
            assert!(!link.url.contains("t="));
            assert!(!link.url.contains("secret"));
        }
    }
    assert!(parse_video_link("https://b23.tv/abc123").is_ok());
    for input in [
        "https://www.bilibili.com/video/BVshort",
        "https://www.bilibili.com/video/av0",
        "https://www.bilibili.com/video/BV0000000001?p=0",
        "https://www.bilibili.com/video/BV0000000001?p=-1",
        "https://www.bilibili.com/video/BV0000000001?p=2&p=3",
        "https://www.bilibili.com:8443/video/BV0000000001",
        "https://name:secret@www.bilibili.com/video/BV0000000001",
        "https://b23.tv/a/b",
        "https://evil.example/video/BV0000000001",
    ] {
        assert!(parse_video_link(input).is_err(), "{input}");
    }
}

#[test]
fn collection_and_non_video_rejections_have_clear_chinese_causes() {
    for input in [
        "https://space.bilibili.com/123/lists/456",
        "https://space.bilibili.com/123/channel/collectiondetail?sid=1",
        "https://space.bilibili.com/123/channel/seriesdetail?sid=1",
    ] {
        assert_eq!(
            parse_video_link(input).unwrap_err(),
            BilibiliError::UnsupportedCollection
        );
        assert!(parse_video_link(input)
            .unwrap_err()
            .to_string()
            .contains("合集或系列"));
    }
    for input in [
        "https://live.bilibili.com/123",
        "https://www.bilibili.com/read/cv123",
        "https://t.bilibili.com/123",
        "https://www.bilibili.com/bangumi/play/ep123",
        "https://space.bilibili.com/123",
    ] {
        assert_eq!(
            parse_video_link(input).unwrap_err(),
            BilibiliError::UnsupportedVideo
        );
    }
}

#[test]
fn external_urls_are_canonical_and_never_contain_playback_time() {
    assert_eq!(
        video_url("BV0000000001").unwrap(),
        "https://www.bilibili.com/video/BV0000000001"
    );
    assert_eq!(
        part_url("BV0000000001", 3).unwrap(),
        "https://www.bilibili.com/video/BV0000000001?p=3"
    );
    assert_eq!(
        channel_url("123").unwrap(),
        "https://space.bilibili.com/123"
    );
    assert_eq!(
        parse_part_id("BV0000000001_p3").unwrap(),
        ("BV0000000001".into(), 3)
    );
    assert!(parse_part_id("BV0000000001_p0").is_err());
}

#[test]
fn image_sources_require_https_public_bfs_hosts_and_bounded_valid_image_bytes() {
    for host in ["i0.hdslb.com", "i1.biliimg.com", "i2.bilivideo.com"] {
        assert!(images::image_url(&format!("https://{host}/bfs/archive/example.jpg")).is_ok());
    }
    for input in [
        "http://i0.hdslb.com/bfs/a",
        "https://hdslb.com/bfs/a",
        "https://i0.hdslb.com.evil.example/bfs/a",
        "https://i0.hdslb.com/not-bfs/a",
        "https://secret@i0.hdslb.com/bfs/a",
        "https://i0.hdslb.com:8443/bfs/a",
    ] {
        assert!(images::image_url(input).is_err(), "{input}");
    }
    assert!(valid_cover(b"GIF89a"));
    assert!(!valid_cover(b"<html>login</html>"));
    let mut large = b"GIF89a".to_vec();
    large.resize(2 * 1024 * 1024 + 1, 0);
    assert!(!valid_cover(&large));
}

#[tokio::test]
#[ignore = "仅显式执行真实 ytd 0.3.4 轻量联网契约验证，不下载音视频"]
async fn real_ytd_034_info_and_channel_contract() -> crate::models::ImportResult<()> {
    let root = tempfile::tempdir()?;
    let policy = YtdPolicy::default();
    let single = info_with_policy("BV1vAU6zVEb2", &policy).await?;
    assert_eq!(single.video_id, "BV1vAU6zVEb2");
    assert_eq!(single.part_count, 1);
    assert_eq!(single.parts.len(), 1);
    let multi = info_with_policy("BV1Jx411k7ez", &policy).await?;
    assert_eq!(multi.video_id, "BV1Jx411k7ez");
    assert_eq!(multi.part_count, 50);
    assert_eq!(multi.parts.len(), 50);
    assert_eq!(multi.parts[49].part, 50);
    let (uid, name, avatar) = preview_channel("https://space.bilibili.com/3985676", None).await?;
    assert_eq!(uid, "3985676");
    assert!(!name.is_empty());
    assert!(images::image_url(avatar.as_deref().unwrap()).is_ok());
    assert!(!root.path().join("library.sqlite").exists());
    println!("ytd 0.3.4 真实契约验证：单 P=1、选集=50 P、UP 主 channel 身份及图片来源通过；未下载媒体、未建立业务数据库");
    Ok(())
}
