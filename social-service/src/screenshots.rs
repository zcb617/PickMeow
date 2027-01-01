use crate::{models::ImportResult, repositories::screenshots};
use std::path::Path;

pub(crate) fn save(
    data: &Path,
    handle: &str,
    post: Option<&str>,
    image: &[u8],
) -> std::io::Result<String> {
    screenshots::save(data, handle, post, image)
}

pub(crate) fn read(data: &Path, name: &str) -> ImportResult<Vec<u8>> {
    screenshots::read(data, name)
}

pub(crate) fn save_post_screenshot(data: &Path, id: i64, handle: &str, image: &[u8]) {
    if save(data, handle, Some(&format!("短文-{id}")), image).is_err() {
        eprintln!("[XBrowser] 短文采集异常时未能保存截图");
    }
}

pub(crate) fn mark_post_screenshots(
    data: &Path,
    id: i64,
    rows: &mut [crate::models::short_post::AuthorRecord],
) {
    let images = screenshots::short_post_images(data, id);
    for row in rows {
        row.has_screenshot = images.contains_key(&row.handle);
    }
}

pub fn post_screenshot(data: &Path, id: i64, handle: &str) -> ImportResult<Vec<u8>> {
    let images = screenshots::short_post_images(data, id);
    let name = images
        .get(handle)
        .ok_or("截图已过期或不可用（仅保留最近 50 张）")?;
    read(data, name)
}
