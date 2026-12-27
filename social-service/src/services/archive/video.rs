use crate::{
    models::{archive::Article, ImportResult},
    platforms::x::article::archive_url,
    repositories::archive::{video_file_exists, Library, VideoFile},
};
use std::path::Path;

pub(super) fn with_video_sources(mut article: Article) -> Article {
    for block in article
        .blocks
        .iter_mut()
        .filter(|block| block.kind == "video")
    {
        if block.missing.is_none() {
            if block
                .file
                .as_deref()
                .is_some_and(|file| video_file_exists(&article.root, &article.relative, file))
            {
                continue;
            }
            block.missing = Some("找不到对应的本地视频".into());
        }
        block.online_video_url = block.url.as_deref().and_then(archive_url);
    }
    article
}

pub(super) fn validated_video(
    data: &Path,
    id: &str,
    version_id: Option<i64>,
    position: i64,
) -> ImportResult<VideoFile> {
    if id.is_empty()
        || !id.bytes().all(|b| b.is_ascii_digit())
        || version_id.is_some_and(|v| v <= 0)
        || position < 0
    {
        return Err("文章、版本或视频位置无效".into());
    }
    let video = Library::open(data)
        .map_err(|_| "无法读取素材库")?
        .video(id, version_id, position)?;
    // Use the same container detection as the X downloader, including its MP4 brands.
    if infer::get(video.header()).map(|kind| kind.mime_type()) != Some(video.expected_mime()) {
        return Err("视频格式与后缀不符或文件已损坏".into());
    }
    Ok(video)
}

pub fn video_poster(
    data: &Path,
    id: &str,
    version_id: Option<i64>,
    position: i64,
) -> ImportResult<Vec<u8>> {
    let video = validated_video(data, id, version_id, position)?;
    #[cfg(target_os = "linux")]
    {
        let (file, format, len) = video.into_input();
        Ok(crate::platforms::archive_video::poster(file, format, len))
    }
    #[cfg(not(target_os = "linux"))]
    {
        drop(video);
        Ok(Vec::new())
    }
}

pub fn open_video(
    data: &Path,
    id: &str,
    version_id: Option<i64>,
    position: i64,
) -> ImportResult<()> {
    let video = validated_video(data, id, version_id, position)?;
    #[cfg(target_os = "linux")]
    {
        let (file, format, len) = video.into_input();
        Ok(crate::platforms::archive_video::open(file, format, len)?)
    }
    #[cfg(not(target_os = "linux"))]
    {
        drop(video);
        Err("当前系统不支持从工作台启动外部视频播放器".into())
    }
}
