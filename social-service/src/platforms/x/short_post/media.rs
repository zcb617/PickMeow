use crate::models::{
    short_post::{PostMedia, PostMediaFormat, PostMediaKind, PostMediaSource},
    ImportResult,
};
use social_common::http::BoundedClient;
use std::{borrow::Cow, sync::OnceLock, time::Duration};
use tokio::sync::Semaphore;
use url::Url;

const MIB: usize = 1024 * 1024;
static CLIENT: OnceLock<Option<BoundedClient>> = OnceLock::new();
static REQUESTS: Semaphore = Semaphore::const_new(4);

pub(crate) async fn read(media: &PostMedia, preview: bool) -> ImportResult<Vec<u8>> {
    let source = source(media, preview).ok_or("没有可读取的 X 媒体")?;
    let client = CLIENT
        .get_or_init(|| BoundedClient::new(Duration::from_secs(20)).ok())
        .as_ref()
        .ok_or("媒体请求无法启动")?;
    let _permit = REQUESTS.acquire().await?;
    let bytes = client
        .get(&source.url, source.max_bytes)
        .await
        .map_err(|_| "无法读取 X 媒体（网络不可用、原地址失效或媒体超限）")?;
    if source.format.extension(&bytes).is_none() {
        return Err("X 媒体格式不受支持".into());
    }
    Ok(bytes)
}

pub(crate) fn source(media: &PostMedia, preview: bool) -> Option<PostMediaSource> {
    let (url, format) = media_url(media, preview)?;
    let max_bytes = match format {
        PostMediaFormat::Image if preview => 2 * MIB,
        PostMediaFormat::Image => 16 * MIB,
        PostMediaFormat::Mp4 | PostMediaFormat::Webm => 32 * MIB,
    };
    Some(PostMediaSource {
        url: url.into(),
        format,
        max_bytes,
    })
}

// Only an archive requests the original size explicitly. Legacy online reads keep
// using the stored address, including the existing small-image preview request.
pub(crate) fn archive_record(media: &PostMedia) -> Cow<'_, PostMedia> {
    if media.kind() == PostMediaKind::Image {
        if let Some(mut url) = media.url.as_deref().and_then(image_url) {
            if url.path().starts_with("/media/") {
                set_image_size(&mut url, "orig");
                return Cow::Owned(PostMedia {
                    url: Some(url.into()),
                    ..media.clone()
                });
            }
        }
    }
    Cow::Borrowed(media)
}

fn cdn_url(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    // Check the original authority as well: URL parsing normalizes empty userinfo and :443.
    let authority = raw
        .strip_prefix("https://")?
        .split(['/', '?', '#'])
        .next()?;
    (raw.len() <= 4096
        && matches!(authority, "pbs.twimg.com" | "video.twimg.com")
        && url.host_str() == Some(authority)
        && url.fragment().is_none())
    .then_some(url)
}

fn image_url(raw: &str) -> Option<Url> {
    let url = cdn_url(raw)?;
    (url.host_str() == Some("pbs.twimg.com")
        && [
            "/media/",
            "/ext_tw_video_thumb/",
            "/amplify_video_thumb/",
            "/tweet_video_thumb/",
        ]
        .iter()
        .any(|prefix| url.path().starts_with(prefix)))
    .then_some(url)
}

fn set_image_size(url: &mut Url, size: &str) {
    let path = url.path().split(':').next().unwrap_or_default().to_owned();
    url.set_path(&path);
    let query: Vec<_> = url
        .query_pairs()
        .filter(|(key, _)| key != "name")
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    url.query_pairs_mut()
        .clear()
        .extend_pairs(query)
        .append_pair("name", size);
}

fn media_url(media: &PostMedia, preview: bool) -> Option<(Url, PostMediaFormat)> {
    let original = media.url.as_deref();
    let thumbnail = media.thumbnail_url.as_deref();
    match (media.kind(), preview) {
        (PostMediaKind::Image, true) => {
            let mut url = thumbnail
                .and_then(image_url)
                .or_else(|| original.and_then(image_url))?;
            if url.path().starts_with("/media/") {
                set_image_size(&mut url, "small");
            }
            Some((url, PostMediaFormat::Image))
        }
        (PostMediaKind::Image, false) => {
            Some((original.and_then(image_url)?, PostMediaFormat::Image))
        }
        (PostMediaKind::Video, true) => {
            Some((thumbnail.and_then(image_url)?, PostMediaFormat::Image))
        }
        (PostMediaKind::Video, false) => {
            let url = cdn_url(original?)?;
            if url.host_str() != Some("video.twimg.com") {
                return None;
            }
            let path = url.path();
            let format = if path.ends_with(".mp4") {
                PostMediaFormat::Mp4
            } else if path.ends_with(".webm") {
                PostMediaFormat::Webm
            } else {
                return None;
            };
            Some((url, format))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_post_media_resolves_only_x_cdn_images_and_playable_video() {
        let mut media = PostMedia {
            kind: "photo".into(),
            url: Some("https://pbs.twimg.com/media/p?format=png&name=orig".into()),
            thumbnail_url: None,
            width: None,
            height: None,
            duration: None,
        };
        let (preview, format) = media_url(&media, true).unwrap();
        assert_eq!(
            preview.as_str(),
            "https://pbs.twimg.com/media/p?format=png&name=small"
        );
        assert_eq!(
            media_url(&media, false).unwrap().0.as_str(),
            media.url.as_deref().unwrap()
        );
        assert_eq!(format.extension(b"\x89PNG\r\n\x1a\n"), Some("png"));
        assert_eq!(format.extension(b"<svg></svg>"), None);
        media.url = Some("https://pbs.twimg.com/media/p.jpg:small".into());
        assert_eq!(
            source(&archive_record(&media), false).unwrap().url,
            "https://pbs.twimg.com/media/p.jpg?name=orig"
        );
        assert_eq!(source(&media, false).unwrap().url, media.url.unwrap());
        media.kind = "gif".into();
        media.url = Some("https://video.twimg.com/tweet_video/p.mp4?tag=1".into());
        assert!(media_url(&media, true).is_none());
        media.thumbnail_url = Some("https://pbs.twimg.com/tweet_video_thumb/p.jpg".into());
        assert_eq!(media_url(&media, true).unwrap().1, PostMediaFormat::Image);
        assert_eq!(media_url(&media, false).unwrap().1, PostMediaFormat::Mp4);
        for remote in [
            "https://video.twimg.com.evil.test/p.mp4",
            "https://video.twimg.com@other.test/p.mp4",
            "https://@video.twimg.com/p.mp4",
            "https://video.twimg.com:443/p.mp4",
            "http://video.twimg.com/p.mp4",
            "https://video.twimg.com/p.m3u8",
            "https://pbs.twimg.com/media/p.mp4",
        ] {
            media.url = Some(remote.into());
            assert!(media_url(&media, false).is_none(), "{remote}");
        }
    }
}
