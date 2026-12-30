use crate::models::ImportResult;

mod ytd;

pub(crate) use ytd::{
    channel_profile, scan_with_policy, ytd_exit_signal, ArchivedPublication, RequestEnd,
    RequestHooks, ScanContext,
};
pub use ytd::{
    cover, info, info_with_policy, shutdown_ytd_invocations, transcript, transcript_with_policy,
    valid_cover, ChannelScan, Eligibility, Metrics, PoTokenPolicy, PoTokenSession, ScanIssue,
    Segment, Transcript, VideoInfo, WordOffset, YoutubeError,
};

use percent_encoding::percent_decode_str;
use url::Url;

use self::YoutubeError::{InvalidChannel, InvalidLink, UnsupportedVideo};

fn web_url(input: &str) -> Option<Url> {
    if input.contains('\\') || input.chars().any(char::is_control) {
        return None;
    }
    let scheme = input.split_once("://")?.0;
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let authority = input[scheme.len() + 3..].split(['/', '?', '#']).next()?;
    let url = Url::parse(input).ok()?;
    if authority.is_empty() || authority.contains('@') || url.port().is_some() {
        return None;
    }
    Some(url)
}

pub fn is_youtube_link(input: &str) -> bool {
    Url::parse(input.trim())
        .ok()
        .and_then(|url| url.host_str().map(video_host))
        .unwrap_or(false)
}

fn video_host(host: &str) -> bool {
    profile_host(host) || host == "youtu.be"
}

pub fn valid_video_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(id_byte)
}

pub fn valid_channel_id(id: &str) -> bool {
    id.len() == 24 && id.starts_with("UC") && id.bytes().all(id_byte)
}

pub fn channel_url(id: &str) -> Result<String, YoutubeError> {
    if !valid_channel_id(id) {
        return Err(InvalidLink);
    }
    Ok(format!("https://www.youtube.com/channel/{id}"))
}

fn id_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
}

pub fn video_url(video_id: &str) -> Result<String, YoutubeError> {
    if !valid_video_id(video_id) {
        return Err(InvalidLink);
    }
    Ok(format!("https://www.youtube.com/watch?v={video_id}"))
}

pub fn parse_video_link(input: &str) -> Result<String, YoutubeError> {
    let url = web_url(input.trim()).ok_or(InvalidLink)?;
    let id = match url.host_str() {
        Some("youtu.be") => {
            let path = url.path().strip_prefix('/').ok_or(InvalidLink)?;
            path.strip_suffix('/').unwrap_or(path).to_owned()
        }
        Some(host) if profile_host(host) => match url.path() {
            "/watch" => {
                let mut ids = url.query_pairs().filter(|(key, _)| key == "v");
                let (_, id) = ids.next().ok_or(InvalidLink)?;
                if ids.next().is_some() {
                    return Err(InvalidLink);
                }
                id.into_owned()
            }
            path if matches!(
                path.split('/').nth(1),
                Some("shorts" | "live" | "playlist" | "post" | "community")
            ) =>
            {
                return Err(UnsupportedVideo)
            }
            _ => return Err(InvalidLink),
        },
        _ => return Err(InvalidLink),
    };
    valid_video_id(&id).then_some(id).ok_or(InvalidLink)
}

fn channel_videos_url(input: &str) -> Result<(String, String), YoutubeError> {
    let url = web_url(input.trim()).ok_or(InvalidChannel)?;
    if url.scheme() != "https" || !url.host_str().is_some_and(profile_host) {
        return Err(InvalidChannel);
    }
    let path = url.path().strip_prefix('/').ok_or(InvalidChannel)?;
    let path = path.strip_suffix('/').unwrap_or(path);
    let path = path.strip_suffix("/videos").unwrap_or(path);
    let path = percent_decode_str(path)
        .decode_utf8()
        .map_err(|_| InvalidChannel)?;
    let (handle, url) = profile(&path).map_err(|_| InvalidChannel)?;
    let url = Url::parse(&format!("{url}/videos")).map_err(|_| InvalidChannel)?;
    Ok((handle, url.into()))
}

pub fn profile_host(host: &str) -> bool {
    matches!(host, "youtube.com" | "www.youtube.com" | "m.youtube.com")
}

pub fn profile(path: &str) -> ImportResult<(String, String)> {
    let handle = path
        .strip_prefix('@')
        .ok_or("请使用 YouTube 的 @账号 频道主页")?;
    let separator = |c| matches!(c, '_' | '-' | '.' | '·');
    if !(1..=30).contains(&handle.chars().count())
        || handle.starts_with(separator)
        || handle.ends_with(separator)
        || !handle.chars().all(|c| c.is_alphanumeric() || separator(c))
    {
        return Err("YouTube 频道账号无效".into());
    }
    Ok((
        handle.to_owned(),
        format!("https://www.youtube.com/@{handle}"),
    ))
}
