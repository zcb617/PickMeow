use crate::{
    models::{
        short_post::{PostMedia, PostMediaKind},
        ImportResult,
    },
    platforms::x::short_post::media,
    repositories::short_post,
};
use std::{
    future::Future,
    path::{Path, PathBuf},
};

enum MediaRead {
    Local(Vec<u8>),
    Online(PostMedia),
}

fn read_media_record(
    data: &Path,
    id: &str,
    depth: u32,
    position: u32,
    preview: bool,
) -> ImportResult<MediaRead> {
    let post = short_post::read_post(data, id).map_err(|_| "无法读取已归档短文")?;
    let (mut post, local) = post.ok_or("未找到已归档短文")?;
    for _ in 0..depth {
        post = *post.quote.ok_or("未找到引用短文")?;
    }
    let record = post
        .media
        .into_iter()
        .nth(position as usize)
        .ok_or("未找到短文媒体")?;
    if depth == 0 {
        // List previews reuse the archived full image; only video previews use a separate file.
        let cover = preview && record.kind() == PostMediaKind::Video;
        if let Some(source) = media::source(&media::archive_record(&record), cover) {
            if let Some(bytes) = local.read(data, id, &source) {
                return Ok(MediaRead::Local(bytes));
            }
        }
    }
    Ok(MediaRead::Online(record))
}

pub(super) async fn read_media_with<F>(
    data: PathBuf,
    id: String,
    depth: u32,
    position: u32,
    preview: bool,
    online: impl FnOnce(PostMedia, bool) -> F,
) -> ImportResult<Vec<u8>>
where
    F: Future<Output = ImportResult<Vec<u8>>>,
{
    let selected = tokio::task::spawn_blocking(move || {
        read_media_record(&data, &id, depth, position, preview)
    })
    .await
    .map_err(|_| "无法读取短文媒体")??;
    match selected {
        MediaRead::Local(bytes) => Ok(bytes),
        MediaRead::Online(record) => online(record, preview).await,
    }
}
