use crate::{
    models::{
        short_post::{ArchivedShortPost, PostMedia, PostMediaKind},
        ImportResult,
    },
    platforms::x::short_post::media,
    repositories::short_post,
};
use std::{
    collections::HashSet,
    future::Future,
    path::{Path, PathBuf},
};

pub fn list_posts(data: &Path) -> ImportResult<Vec<ArchivedShortPost>> {
    let mut posts = short_post::list_posts(data).map_err(|_| "无法读取已归档短文")?;
    for entry in &mut posts {
        let mut seen = HashSet::new();
        entry.reposters.retain(|author| {
            seen.insert(author.handle.trim_start_matches('@').to_ascii_lowercase())
        });
    }
    posts.sort_unstable_by(|a, b| {
        b.post
            .published_ms
            .cmp(&a.post.published_ms)
            .then_with(|| a.post.id.cmp(&b.post.id))
    });
    Ok(posts)
}

pub fn set_favorite(data: &Path, id: &str, enabled: bool) -> ImportResult<()> {
    // The repository targets the top-level archive, not any nested quoted post.
    short_post::set_favorite(data, id, enabled)
}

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

pub async fn read_media(
    data: PathBuf,
    id: String,
    depth: u32,
    position: u32,
    preview: bool,
) -> ImportResult<Vec<u8>> {
    read_media_with(
        data,
        id,
        depth,
        position,
        preview,
        |record, preview| async move { media::read(&record, preview).await },
    )
    .await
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
