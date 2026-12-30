use super::super::{parse_video_link, profile, profile_host, valid_channel_id, video_url, web_url};
use super::cli::{Cli, Operation};
use super::po_token::PoTokenPolicy;
use super::YoutubeError::{
    IdentityMismatch, InvalidChannel, InvalidResponse, NotPublished, UnconfirmedVideo,
};
use super::{Eligibility, Metrics, Segment, Transcript, VideoInfo, WordOffset, YoutubeError};
use chrono::{Datelike, NaiveDate, Utc};
use serde::Deserialize;
use serde_json::Number;

#[derive(Deserialize)]
struct InfoReply {
    id: Option<String>,
    channel_id: Option<String>,
    channel: Option<String>,
    uploader: Option<String>,
    uploader_id: Option<String>,
    title: Option<String>,
    webpage_url: Option<String>,
    upload_date: Option<String>,
    timestamp: Option<Number>,
    live_status: Option<String>,
    thumbnail: Option<String>,
    thumbnails: Option<Vec<Thumbnail>>,
    duration: Option<f64>,
    view_count: Option<Number>,
    like_count: Option<Number>,
    comment_count: Option<Number>,
}

#[derive(Deserialize)]
struct Thumbnail {
    url: Option<String>,
}

fn nonempty(s: Option<String>) -> Option<String> {
    s.filter(|s| !s.trim().is_empty())
}

fn duration(secs: Option<f64>) -> Option<f64> {
    secs.filter(|s| s.is_finite() && *s >= 0.0)
}

fn published_seconds(value: Option<Number>) -> Option<i64> {
    let n = value?;
    if let Some(seconds) = n.as_i64() {
        return seconds.checked_mul(1000).filter(|ms| *ms >= 0);
    }
    let ms = n.as_f64()? * 1000.0;
    (ms.is_finite() && (0.0..i64::MAX as f64).contains(&ms)).then_some(ms as i64)
}

fn published_date(raw: Option<&str>, format: &str) -> Option<String> {
    let raw = raw?;
    let date = NaiveDate::parse_from_str(raw, format).ok()?;
    if !(1..=9999).contains(&date.year()) || date.format(format).to_string() != raw {
        return None;
    }
    Some(date.format("%Y-%m-%d").to_string())
}

pub(super) fn returned_video_type(url: &str, video_id: &str) -> Result<Eligibility, YoutubeError> {
    if let Ok(id) = parse_video_link(url) {
        return (id == video_id)
            .then_some(Eligibility::Unconfirmed)
            .ok_or(IdentityMismatch);
    }
    let url = web_url(url).ok_or(IdentityMismatch)?;
    let mut path = url.path_segments().ok_or(IdentityMismatch)?;
    if url.host_str().is_some_and(profile_host)
        && matches!(path.next(), Some("shorts" | "live"))
        && path.next() == Some(video_id)
        && matches!((path.next(), path.next()), (None | Some(""), None))
    {
        return Ok(Eligibility::Unsupported);
    }
    Err(IdentityMismatch)
}

pub(super) async fn query_info(cli: &Cli, video_id: &str) -> Result<VideoInfo, YoutubeError> {
    let url = video_url(video_id)?;
    let data: InfoReply = cli.invoke(Operation::Info(&url)).await?;
    let channel_id = data
        .channel_id
        .filter(|s| valid_channel_id(s))
        .ok_or(UnconfirmedVideo)?;
    match data.id.as_deref() {
        Some(id) if id != video_id => return Err(IdentityMismatch),
        None => return Err(UnconfirmedVideo),
        _ => {}
    }
    let eligibility = match data.webpage_url {
        Some(returned) => returned_video_type(&returned, video_id)?,
        None => Eligibility::Unconfirmed,
    };
    let observed_ms = Utc::now().timestamp_millis();
    let published_ms = published_seconds(data.timestamp);
    let eligibility = match data.live_status.as_deref() {
        Some("is_upcoming") => Eligibility::NotPublished,
        Some("is_live" | "was_live" | "post_live") => Eligibility::Unsupported,
        _ if published_ms.is_some_and(|ms| ms > observed_ms) => Eligibility::NotPublished,
        _ => eligibility,
    };
    let thumbnail_url = data
        .thumbnail
        .into_iter()
        .chain(
            data.thumbnails
                .into_iter()
                .flatten()
                .rev()
                .filter_map(|t| t.url),
        )
        .find(|url| !url.trim().is_empty());
    Ok(VideoInfo {
        video_id: video_id.to_owned(),
        channel_id,
        channel_handle_key: data
            .uploader_id
            .as_deref()
            .and_then(|handle| profile(handle).ok())
            .map(|(handle, _)| handle.to_lowercase()),
        channel_name: nonempty(data.channel)
            .or_else(|| nonempty(data.uploader))
            .ok_or(UnconfirmedVideo)?,
        title: nonempty(data.title).ok_or(UnconfirmedVideo)?,
        url,
        eligibility,
        published_ms,
        published_date: published_date(data.upload_date.as_deref(), "%Y%m%d"),
        duration_seconds: duration(data.duration),
        thumbnail_url,
        metrics: Metrics {
            observed_ms,
            view_count: data.view_count.and_then(|n| n.as_u64()),
            like_count: data.like_count.and_then(|n| n.as_u64()),
            comment_count: data.comment_count.and_then(|n| n.as_u64()),
        },
    })
}

/// ytd 0.2.0 `info` does not expose ordinary-video classification for every watch URL.
pub async fn info(video_id: &str) -> Result<VideoInfo, YoutubeError> {
    info_with_policy(video_id, &PoTokenPolicy::Disabled).await
}

pub async fn info_with_policy(
    video_id: &str,
    po_token: &PoTokenPolicy,
) -> Result<VideoInfo, YoutubeError> {
    let cli = Cli::with_policy(po_token.clone());
    query_info(&cli, video_id).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TranscriptReply {
    video_id: String,
    channel_id: String,
    channel_name: String,
    title: String,
    url: String,
    observed_ms: i64,
    published_ms: Option<i64>,
    published_date: Option<String>,
    duration_seconds: Option<f64>,
    thumbnail_url: Option<String>,
    view_count: Option<u64>,
    like_count: Option<u64>,
    comment_count: Option<u64>,
    language: Option<String>,
    text: String,
    source: Option<String>,
    segments: Option<Vec<SegmentReply>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SegmentReply {
    start_ms: Option<i64>,
    end_ms: Option<i64>,
    text: String,
    #[serde(default)]
    append: bool,
    #[serde(default)]
    offsets: Vec<OffsetReply>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OffsetReply {
    offset_ms: i64,
    text: String,
}

impl TryFrom<SegmentReply> for Segment {
    type Error = YoutubeError;

    fn try_from(raw: SegmentReply) -> Result<Self, Self::Error> {
        if raw.text.trim().is_empty()
            || raw.start_ms.is_some_and(|n| n < 0)
            || raw.end_ms.is_some_and(|n| n < 0)
            || raw
                .start_ms
                .zip(raw.end_ms)
                .is_some_and(|(start, end)| start > end)
            || raw.offsets.iter().any(|o| o.offset_ms < 0)
        {
            return Err(InvalidResponse);
        }
        Ok(Self {
            start_ms: raw.start_ms,
            end_ms: raw.end_ms,
            text: raw.text,
            append: raw.append,
            offsets: raw
                .offsets
                .into_iter()
                .map(|o| WordOffset {
                    offset_ms: o.offset_ms,
                    text: o.text,
                })
                .collect(),
        })
    }
}

pub(super) async fn query_transcript(
    cli: &Cli,
    video_id: &str,
    expected_channel_id: Option<&str>,
    use_gpu: bool,
) -> Result<Transcript, YoutubeError> {
    if expected_channel_id.is_some_and(|id| !valid_channel_id(id)) {
        return Err(InvalidChannel);
    }
    let url = video_url(video_id)?;
    let mut audio_finished = None;
    let data: TranscriptReply = cli
        .invoke_with_audio_marker(Operation::Transcript(&url, use_gpu), &mut audio_finished)
        .await?;
    if data.video_id != video_id
        || expected_channel_id.is_some_and(|expected| expected != data.channel_id)
        || data.url != url
    {
        return Err(IdentityMismatch);
    }
    if !valid_channel_id(&data.channel_id)
        || data.channel_name.trim().is_empty()
        || data.title.trim().is_empty()
    {
        return Err(UnconfirmedVideo);
    }
    let date = published_date(data.published_date.as_deref(), "%Y-%m-%d");
    if data.observed_ms < 0
        || data.published_ms.is_some_and(|ms| ms < 0)
        || date.is_none()
        || data.text.trim().is_empty()
    {
        return Err(InvalidResponse);
    }
    if data.published_ms.is_some_and(|ms| ms > data.observed_ms) {
        return Err(NotPublished);
    }
    let segments = data
        .segments
        .unwrap_or_default()
        .into_iter()
        .map(Segment::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Transcript {
        video: VideoInfo {
            video_id: data.video_id,
            channel_id: data.channel_id,
            channel_handle_key: None,
            channel_name: data.channel_name,
            title: data.title,
            url,
            eligibility: Eligibility::Normal,
            published_ms: data.published_ms,
            published_date: date,
            duration_seconds: duration(data.duration_seconds),
            thumbnail_url: nonempty(data.thumbnail_url),
            metrics: Metrics {
                observed_ms: data.observed_ms,
                view_count: data.view_count,
                like_count: data.like_count,
                comment_count: data.comment_count,
            },
        },
        text: data.text,
        language: data.language,
        segments,
        remote_finished: audio_finished.filter(|_| data.source.as_deref() == Some("whisper")),
    })
}

/// Downloads only the transcript using ytd's own classification and subtitle/audio fallback.
pub async fn transcript(
    video_id: &str,
    expected_channel_id: Option<&str>,
) -> Result<Transcript, YoutubeError> {
    transcript_with_policy(
        video_id,
        expected_channel_id,
        &PoTokenPolicy::Disabled,
        false,
    )
    .await
}

pub async fn transcript_with_policy(
    video_id: &str,
    expected_channel_id: Option<&str>,
    po_token: &PoTokenPolicy,
    use_gpu: bool,
) -> Result<Transcript, YoutubeError> {
    query_transcript(
        &Cli::with_policy(po_token.clone()),
        video_id,
        expected_channel_id,
        use_gpu,
    )
    .await
}
