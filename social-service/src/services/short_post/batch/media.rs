use crate::{
    models::{
        short_post::{PostMedia, PostMediaKind, ShortPost},
        ImportResult,
    },
    platforms::x::short_post::media,
    repositories::short_post::AuthorMedia,
};
use std::{
    collections::{BTreeMap, HashSet},
    future::Future,
    path::Path,
};

pub(super) async fn archive<'a, F>(
    data: &'a Path,
    posts: &[ShortPost],
    download: &impl Fn(PostMedia, bool) -> F,
) -> (AuthorMedia<'a>, Option<String>)
where
    F: Future<Output = ImportResult<Vec<u8>>>,
{
    let mut archive = AuthorMedia::new(data);
    let mut seen = HashSet::new();
    let mut missing = BTreeMap::<String, usize>::new();
    for post in posts {
        // A quote belongs to another post. Only the original post's own media are archived.
        for record in &post.media {
            let kind = record.kind();
            if kind == PostMediaKind::Unsupported {
                continue;
            }
            let record = media::archive_record(record);
            for preview in [false, true] {
                if preview && (kind != PostMediaKind::Video || record.thumbnail_url.is_none()) {
                    continue;
                }
                let source = media::source(&record, preview);
                let raw = if preview {
                    &record.thumbnail_url
                } else {
                    &record.url
                };
                let url = source
                    .as_ref()
                    .map(|source| source.url.clone())
                    .or_else(|| raw.clone());
                if !seen.insert((&post.id, url, preview)) {
                    continue;
                }
                let reason = match source {
                    None if kind == PostMediaKind::Video && !preview => {
                        "没有可播放的 X 视频直链".into()
                    }
                    None => "没有可读取的 X 图片地址".into(),
                    Some(source) => match archive.contains(&post.id, &source) {
                        Ok(true) => continue,
                        Err(_) => "无法检查短文媒体归档".into(),
                        Ok(false) => match download(record.as_ref().clone(), preview).await {
                            Err(error) => error.to_string(),
                            Ok(bytes) => match archive.save(&post.id, source, &bytes) {
                                Ok(()) => continue,
                                Err(_) => "无法保存短文媒体文件".into(),
                            },
                        },
                    },
                };
                *missing.entry(reason).or_default() += 1;
            }
        }
    }
    let warning = if missing.is_empty() {
        None
    } else {
        let count: usize = missing.values().sum();
        let reasons = missing
            .into_iter()
            .map(|(reason, count)| format!("{reason}（{count} 项）"))
            .collect::<Vec<_>>()
            .join("、");
        Some(format!("短文媒体缺件 {count} 项：{reasons}"))
    };
    (archive, warning)
}
