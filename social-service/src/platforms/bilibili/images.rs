use super::VideoInfo;
use crate::models::ImportResult;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::time::Duration;
use url::Url;
const LIMIT: usize = 2 * 1024 * 1024;

pub fn valid_cover(bytes: &[u8]) -> bool {
    bytes.len() <= LIMIT && infer::is_image(bytes)
}
pub(super) fn image_url(input: &str) -> ImportResult<Url> {
    let url = Url::parse(input)?;
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || !url.host_str().is_some_and(|host| {
            [".hdslb.com", ".biliimg.com", ".bilivideo.com"]
                .iter()
                .any(|suffix| host.ends_with(suffix))
        })
        || !url.path().starts_with("/bfs/")
    {
        return Err("B 站图片地址无效".into());
    }
    Ok(url)
}
async fn download(input: &str) -> ImportResult<Vec<u8>> {
    let url = image_url(input)?;
    let bytes = social_common::http::BoundedClient::new(Duration::from_secs(20))?
        .get_with_referer(url.as_str(), LIMIT, Some("https://www.bilibili.com/"))
        .await?;
    if !valid_cover(&bytes) {
        return Err("B 站图片格式无效或超出大小上限".into());
    }
    Ok(bytes)
}
pub async fn cover(info: &VideoInfo) -> Option<Vec<u8>> {
    download(info.thumbnail_url.as_deref()?).await.ok()
}
pub(super) async fn avatar(url: &str) -> ImportResult<String> {
    let bytes = download(url).await?;
    let kind = infer::get(&bytes).ok_or("B 站头像格式无效")?;
    Ok(format!(
        "data:{};base64,{}",
        kind.mime_type(),
        STANDARD.encode(bytes)
    ))
}
