use super::BilibiliError::{
    IdentityMismatch, InvalidChannel, InvalidResponse, NotPublished, UnconfirmedVideo,
};
use super::{
    cli::{Cli, Operation},
    parse_part_id, parse_video_link, part_url, profile, valid_channel_id, valid_video_id,
    video_url, BilibiliError, Eligibility, Metrics, Segment, Transcript, VideoInfo, WordOffset,
    YtdPolicy,
};
use crate::models::{bilibili::Part, ImportResult};
use chrono::{Datelike, NaiveDate, Utc};
use serde::Deserialize;
use std::path::PathBuf;

fn nonempty(value: Option<String>) -> Option<String> {
    value.filter(|s| !s.trim().is_empty())
}
fn duration(value: Option<f64>) -> Option<f64> {
    value.filter(|s| s.is_finite() && *s >= 0.0)
}
fn published_date(raw: Option<&str>, format: &str) -> Option<String> {
    let raw = raw?;
    let date = NaiveDate::parse_from_str(raw, format).ok()?;
    (date.year() > 0 && date.year() <= 9999 && date.format(format).to_string() == raw)
        .then(|| date.to_string())
}
#[derive(Deserialize)]
struct InfoReply {
    id: String,
    uploader_id: String,
    uploader: String,
    title: String,
    webpage_url: String,
    upload_date: Option<String>,
    timestamp: Option<f64>,
    duration: Option<f64>,
    thumbnail: Option<String>,
    view_count: Option<u64>,
    like_count: Option<u64>,
    comment_count: Option<u64>,
    part_count: u32,
    parts: Option<Vec<PartReply>>,
    live_status: Option<String>,
}
#[derive(Deserialize)]
struct PartReply {
    part: u32,
    title: String,
    duration: Option<f64>,
    url: String,
}
pub fn milliseconds(secs: Option<f64>) -> Option<i64> {
    let ms = duration(secs)? * 1000.0;
    (ms < i64::MAX as f64).then_some(ms.round() as i64)
}
pub(super) async fn query_info(cli: &Cli, input: &str) -> Result<VideoInfo, BilibiliError> {
    let link = parse_video_link(input)?;
    let raw: InfoReply = cli.invoke(Operation::Info(&link.url)).await?;
    let returned = parse_video_link(&raw.webpage_url)?;
    let bvid = returned
        .url
        .split("/video/")
        .nth(1)
        .and_then(|s| s.split('?').next())
        .filter(|s| valid_video_id(s))
        .ok_or(IdentityMismatch)?
        .to_owned();
    let raw_id = raw.id.strip_suffix("_p1").unwrap_or(&raw.id);
    let (id, selected_part) = parse_part_id(raw_id)?;
    if id != bvid
        || link.part.is_some_and(|p| p != selected_part)
        || returned.part.unwrap_or(1) != selected_part
        || !valid_channel_id(&raw.uploader_id)
    {
        return Err(IdentityMismatch);
    }
    if let Some(requested) = link
        .url
        .split("/video/")
        .nth(1)
        .and_then(|s| s.split('?').next())
        .filter(|s| valid_video_id(s))
    {
        if requested != bvid {
            return Err(IdentityMismatch);
        }
    }
    if raw.part_count == 0
        || selected_part > raw.part_count
        || raw.title.trim().is_empty()
        || raw.uploader.trim().is_empty()
    {
        return Err(InvalidResponse);
    }
    let mut parts = raw
        .parts
        .unwrap_or_default()
        .into_iter()
        .map(|p| {
            if p.title.trim().is_empty() || p.url != part_url(&bvid, p.part)? {
                return Err(InvalidResponse);
            }
            Ok(Part {
                part: p.part,
                title: p.title,
                duration_ms: milliseconds(p.duration),
                url: p.url,
            })
        })
        .collect::<Result<Vec<_>, BilibiliError>>()?;
    if parts.is_empty() && raw.part_count == 1 {
        parts.push(Part {
            part: 1,
            title: raw.title.clone(),
            duration_ms: milliseconds(raw.duration),
            url: part_url(&bvid, 1)?,
        });
    }
    if parts.len() != raw.part_count as usize
        || parts
            .iter()
            .enumerate()
            .any(|(i, p)| p.part as usize != i + 1)
    {
        return Err(InvalidResponse);
    }
    let now = Utc::now().timestamp_millis();
    let published_ms = milliseconds(raw.timestamp);
    let published_date = published_date(raw.upload_date.as_deref(), "%Y%m%d");
    let future_day = published_date
        .as_deref()
        .and_then(|day| day.parse::<NaiveDate>().ok())
        .is_some_and(|day| day > chrono::Local::now().date_naive());
    let eligibility = if raw.live_status.as_deref() == Some("is_upcoming")
        || published_ms.is_some_and(|ms| ms > now)
        || future_day
    {
        Eligibility::NotPublished
    } else if matches!(
        raw.live_status.as_deref(),
        Some("is_live" | "was_live" | "post_live")
    ) {
        Eligibility::Unsupported
    } else {
        Eligibility::Normal
    };
    Ok(VideoInfo {
        video_id: bvid.clone(),
        channel_id: raw.uploader_id,
        channel_name: raw.uploader,
        title: raw.title,
        url: video_url(&bvid)?,
        eligibility,
        published_ms,
        published_date,
        duration_seconds: duration(raw.duration),
        thumbnail_url: raw.thumbnail,
        part_count: raw.part_count,
        parts,
        metrics: Metrics {
            observed_ms: now,
            view_count: raw.view_count,
            like_count: raw.like_count,
            comment_count: raw.comment_count,
        },
    })
}
pub async fn info_with_policy(input: &str, policy: &YtdPolicy) -> Result<VideoInfo, BilibiliError> {
    let url = if valid_video_id(input) {
        video_url(input)?
    } else {
        parse_video_link(input)?.url
    };
    query_info(&Cli::with_policy(policy.clone()), &url).await
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChannelReply {
    channel_id: String,
    channel_name: String,
    avatar_url: Option<String>,
}
pub async fn preview_channel(
    url: &str,
    cookies: Option<PathBuf>,
) -> ImportResult<(String, String, Option<String>)> {
    let (uid, url) = profile(url)?;
    let raw: ChannelReply = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        Cli::with_policy(YtdPolicy {
            cookies,
            ..Default::default()
        })
        .invoke(Operation::Channel(&url)),
    )
    .await
    .map_err(|_| BilibiliError::TimedOut)??;
    if raw.channel_id != uid || raw.channel_name.trim().is_empty() {
        return Err(IdentityMismatch.into());
    }
    Ok((uid, raw.channel_name, raw.avatar_url))
}
pub async fn channel_profile(
    url: &str,
    cookies: Option<PathBuf>,
) -> ImportResult<(String, String, Option<String>)> {
    let (uid, name, avatar) = preview_channel(url, cookies).await?;
    let avatar = match avatar {
        Some(url) => Some(super::images::avatar(&url).await?),
        None => None,
    };
    Ok((uid, name, avatar))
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
    type Error = BilibiliError;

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
) -> Result<Transcript, BilibiliError> {
    if expected_channel_id.is_some_and(|id| !valid_channel_id(id)) {
        return Err(InvalidChannel);
    }
    let (bvid, part) = super::parse_part_id(video_id)?;
    let url = super::part_url(&bvid, part)?;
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
            video_id: bvid,
            part_count: 1,
            parts: vec![],
            channel_id: data.channel_id,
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

pub async fn transcript_with_policy(
    video_id: &str,
    expected_channel_id: Option<&str>,
    policy: &YtdPolicy,
    use_gpu: bool,
) -> Result<Transcript, BilibiliError> {
    query_transcript(
        &Cli::with_policy(policy.clone()),
        video_id,
        expected_channel_id,
        use_gpu,
    )
    .await
}
