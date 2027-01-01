use super::BilibiliError::{
    self, InvalidChannel, InvalidLink, UnsupportedCollection, UnsupportedVideo,
};
use url::Url;

pub fn valid_channel_id(id: &str) -> bool {
    id.starts_with(|c: char| ('1'..='9').contains(&c)) && id.bytes().all(|b| b.is_ascii_digit())
}
pub fn valid_video_id(id: &str) -> bool {
    id.len() == 12 && id.starts_with("BV") && id[2..].bytes().all(|b| b.is_ascii_alphanumeric())
}
fn web_url(input: &str) -> Result<Url, BilibiliError> {
    if input.contains('\\') || input.chars().any(char::is_control) {
        return Err(InvalidLink);
    }
    let url = Url::parse(input).map_err(|_| InvalidLink)?;
    let authority = input
        .split_once("://")
        .ok_or(InvalidLink)?
        .1
        .split(['/', '?', '#'])
        .next()
        .ok_or(InvalidLink)?;
    if !matches!(url.scheme(), "http" | "https") || authority.contains('@') || url.port().is_some()
    {
        return Err(InvalidLink);
    }
    Ok(url)
}
pub fn is_bilibili_link(input: &str) -> bool {
    Url::parse(input.trim()).ok().is_some_and(|u| {
        u.host_str()
            .is_some_and(|h| h == "b23.tv" || h == "bilibili.com" || h.ends_with(".bilibili.com"))
    })
}
pub fn profile(input: &str) -> Result<(String, String), BilibiliError> {
    let url = web_url(input.trim()).map_err(|_| InvalidChannel)?;
    if url.scheme() != "https" || url.host_str() != Some("space.bilibili.com") {
        return Err(InvalidChannel);
    }
    let path = url.path().strip_prefix('/').ok_or(InvalidChannel)?;
    let path = path.strip_suffix('/').unwrap_or(path);
    if path.contains("/lists/")
        || path.contains("collectiondetail")
        || path.contains("seriesdetail")
    {
        return Err(UnsupportedCollection);
    }
    let uid = path
        .strip_suffix("/upload/video")
        .or_else(|| path.strip_suffix("/video"))
        .unwrap_or(path);
    if !valid_channel_id(uid) {
        return Err(InvalidChannel);
    }
    Ok((uid.to_owned(), channel_url(uid)?))
}
pub fn channel_url(uid: &str) -> Result<String, BilibiliError> {
    if !valid_channel_id(uid) {
        return Err(InvalidChannel);
    }
    Ok(format!("https://space.bilibili.com/{uid}"))
}
pub fn video_url(bvid: &str) -> Result<String, BilibiliError> {
    if !valid_video_id(bvid) {
        return Err(InvalidLink);
    }
    Ok(format!("https://www.bilibili.com/video/{bvid}"))
}
pub fn part_url(bvid: &str, part: u32) -> Result<String, BilibiliError> {
    if part == 0 {
        return Err(InvalidLink);
    }
    Ok(format!("{}?p={part}", video_url(bvid)?))
}
pub fn video_id(bvid: &str, part: u32) -> Result<String, BilibiliError> {
    video_url(bvid)?;
    if part == 0 {
        return Err(InvalidLink);
    }
    Ok(if part == 1 {
        bvid.to_owned()
    } else {
        format!("{bvid}_p{part}")
    })
}
pub fn parse_part_id(id: &str) -> Result<(String, u32), BilibiliError> {
    let (bvid, part) = match id.split_once("_p") {
        Some((bvid, part)) => (bvid, part.parse::<u32>().map_err(|_| InvalidLink)?),
        None => (id, 1),
    };
    if video_id(bvid, part)? != id {
        return Err(InvalidLink);
    }
    Ok((bvid.to_owned(), part))
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoLink {
    pub url: String,
    pub part: Option<u32>,
}
pub fn parse_video_link(input: &str) -> Result<VideoLink, BilibiliError> {
    let url = web_url(input.trim())?;
    let path = url.path().strip_suffix('/').unwrap_or(url.path());
    if path.contains("/lists") || path.contains("collectiondetail") || path.contains("seriesdetail")
    {
        return Err(UnsupportedCollection);
    }
    let valid = match url.host_str() {
        Some("b23.tv") => {
            let id = path.strip_prefix('/').unwrap_or_default();
            !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric())
        }
        Some("bilibili.com" | "www.bilibili.com" | "m.bilibili.com") => {
            let id = path.strip_prefix("/video/").ok_or(UnsupportedVideo)?;
            valid_video_id(id) || id.strip_prefix("av").is_some_and(valid_channel_id)
        }
        Some(host) if host.ends_with(".bilibili.com") => return Err(UnsupportedVideo),
        _ => false,
    };
    if !valid {
        return Err(InvalidLink);
    }
    let mut parts = url.query_pairs().filter(|(k, _)| k == "p");
    let part = parts
        .next()
        .map(|(_, v)| {
            if !valid_channel_id(&v) {
                return Err(InvalidLink);
            }
            v.parse::<u32>().map_err(|_| InvalidLink)
        })
        .transpose()?;
    if parts.next().is_some() {
        return Err(InvalidLink);
    }
    let mut canonical = url.clone();
    canonical.set_fragment(None);
    canonical.set_query(None);
    if let Some(p) = part {
        canonical.set_query(Some(&format!("p={p}")));
    }
    Ok(VideoLink {
        url: canonical.into(),
        part,
    })
}
