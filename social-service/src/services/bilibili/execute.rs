use super::{date, tasks::Work, Bilibili};
use crate::{
    models::{
        account::Follow,
        bilibili::{
            AttemptResult, AttemptStatus, MetricSnapshot, Metrics, Transcript, Video, VideoFailure,
            Window, USER_STOP_REASON,
        },
        ImportResult,
    },
    platforms::bilibili::{self as platform, BilibiliError, Eligibility, VideoInfo},
    repositories::bilibili::Archive,
};
use std::{collections::HashMap, path::Path};
#[derive(Clone, Copy)]
pub(super) struct ArchiveAttempt {
    pub key: (i64, i64),
    pub planned_ms: Option<i64>,
}
pub(super) enum VideoOutcome {
    Added,
    Placeholder,
    Existing,
    Excluded(BilibiliError),
}
pub(super) fn excluded(value: Eligibility) -> Option<BilibiliError> {
    match value {
        Eligibility::Unsupported => Some(BilibiliError::UnsupportedVideo),
        Eligibility::NotPublished => Some(BilibiliError::NotPublished),
        _ => None,
    }
}
fn is_excluded(error: BilibiliError) -> bool {
    matches!(
        error,
        BilibiliError::UnsupportedVideo
            | BilibiliError::NotPublished
            | BilibiliError::PrivateOrMembersOnly
            | BilibiliError::VideoUnavailable
    )
}
pub(super) fn result(
    complete_scan: bool,
    failures: Vec<VideoFailure>,
    reason: Option<String>,
    assessed: bool,
) -> AttemptResult {
    AttemptResult {
        status: if failures.is_empty() && reason.is_none() {
            AttemptStatus::Success
        } else if assessed {
            AttemptStatus::Partial
        } else {
            AttemptStatus::Failed
        },
        added: 0,
        placeholders_added: 0,
        complete_scan,
        failures,
        reason,
    }
}
fn interrupted(failures: Vec<VideoFailure>, reason: &str) -> AttemptResult {
    AttemptResult {
        status: AttemptStatus::Interrupted,
        added: 0,
        placeholders_added: 0,
        complete_scan: false,
        failures,
        reason: Some(reason.into()),
    }
}
fn failure(id: &str, reason: impl std::fmt::Display) -> VideoFailure {
    VideoFailure {
        video_id: id.into(),
        reason: reason.to_string(),
    }
}
fn snapshot(metrics: &platform::Metrics, planned_ms: Option<i64>) -> Option<MetricSnapshot> {
    let exact = |n: Option<u64>| n.and_then(|n| i64::try_from(n).ok());
    let values = Metrics {
        views: exact(metrics.view_count),
        likes: exact(metrics.like_count),
        comments: exact(metrics.comment_count),
    };
    if values.is_empty() {
        return None;
    }
    Some(MetricSnapshot {
        observed_ms: metrics.observed_ms,
        planned_ms,
        observed_date: planned_ms.and_then(|_| date::local_day(metrics.observed_ms).ok()),
        values,
    })
}
fn verify_video(info: &VideoInfo, id: &str, channel: Option<&str>) -> Result<(), BilibiliError> {
    if !platform::valid_video_id(id)
        || info.video_id != id
        || !platform::valid_channel_id(&info.channel_id)
        || channel.is_some_and(|c| c != info.channel_id)
    {
        return Err(BilibiliError::IdentityMismatch);
    }
    Ok(())
}
fn published_day(info: &VideoInfo) -> ImportResult<chrono::NaiveDate> {
    Ok(date::parse(
        info.published_date
            .as_deref()
            .ok_or(BilibiliError::PublicationTimeMissing)?,
    )?)
}
fn material(info: &VideoInfo) -> ImportResult<Video> {
    Ok(Video {
        bvid: info.video_id.clone(),
        channel_id: info.channel_id.clone(),
        channel_name: info.channel_name.clone(),
        title: info.title.clone(),
        url: platform::video_url(&info.video_id)?,
        published_date: published_day(info)?.to_string(),
        duration_ms: info.duration_seconds.and_then(|s| {
            let ms = s * 1000.0;
            (ms.is_finite() && ms >= 0.0 && ms < i64::MAX as f64).then_some(ms.round() as i64)
        }),
        part_count: info.part_count,
    })
}
async fn placeholder(
    data: &Path,
    info: &VideoInfo,
    attempt: ArchiveAttempt,
) -> ImportResult<VideoOutcome> {
    let video = material(info)?;
    let cover = platform::cover(info).await;
    let metrics = snapshot(&info.metrics, attempt.planned_ms)
        .into_iter()
        .collect::<Vec<_>>();
    let added = Bilibili::open(data)?.save_placeholder_for_attempt(
        &video,
        &info.parts,
        cover.as_deref(),
        &metrics,
        Some(attempt.key),
    )?;
    Ok(if added {
        VideoOutcome::Placeholder
    } else {
        VideoOutcome::Existing
    })
}
async fn archive(
    data: &Path,
    info: &VideoInfo,
    part: u32,
    transcript: &platform::Transcript,
    attempt: ArchiveAttempt,
) -> ImportResult<VideoOutcome> {
    verify_video(&transcript.video, &info.video_id, Some(&info.channel_id))?;
    if transcript.text.trim().is_empty() {
        return Err(BilibiliError::TranscriptFailed.into());
    }
    let video = material(info)?;
    let directory = info
        .parts
        .get(part.checked_sub(1).ok_or("分集序号无效")? as usize)
        .ok_or("分集序号越界")?;
    let text = Transcript {
        text: transcript.text.clone(),
        language: transcript.language.clone(),
        segments: transcript
            .segments
            .iter()
            .map(|s| crate::models::bilibili::TranscriptSegment {
                start_ms: s.start_ms,
                end_ms: s.end_ms,
                text: s.text.clone(),
                append: s.append,
                offsets: s
                    .offsets
                    .iter()
                    .map(|o| crate::models::bilibili::TranscriptWordOffset {
                        offset_ms: o.offset_ms,
                        text: o.text.clone(),
                    })
                    .collect(),
            })
            .collect(),
    };
    let first = !Bilibili::open(data)?.contains(&video.bvid)?;
    let cover = if first {
        platform::cover(info).await
    } else {
        None
    };
    let metrics = if first {
        snapshot(&info.metrics, attempt.planned_ms)
            .into_iter()
            .collect::<Vec<_>>()
    } else {
        vec![]
    };
    // Even direct collection of P=N creates the complete directory, preserving other collected parts.
    if info.part_count > 1 {
        Bilibili::open(data)?.save_placeholder(&video, &info.parts, cover.as_deref(), &metrics)?;
    }
    let added = Bilibili::open(data)?.archive_for_attempt(
        &Archive {
            video: &video,
            part: directory,
            transcript: &text,
            collected_ms: super::now_ms(),
            cover: cover.as_deref(),
            snapshots: if info.part_count > 1 { &[] } else { &metrics },
        },
        Some(attempt.key),
    )?;
    Ok(if added {
        VideoOutcome::Added
    } else {
        VideoOutcome::Existing
    })
}
pub(super) async fn collect_link(
    data: &Path,
    input: &str,
    key: (i64, i64),
    policy: &platform::YtdPolicy,
    use_gpu: bool,
) -> ImportResult<VideoOutcome> {
    let link = platform::parse_video_link(input)?;
    let info = platform::info_with_policy(&link.url, policy).await?;
    if let Some(reason) = excluded(info.eligibility) {
        return Ok(VideoOutcome::Excluded(reason));
    }
    let target_id = platform::video_id(&info.video_id, link.part.unwrap_or(1))?;
    Bilibili::open(data)?.resolve_video_target(key.0, key.1, &target_id, &info.channel_id)?;
    let attempt = ArchiveAttempt {
        key,
        planned_ms: None,
    };
    if info.part_count > 1 && link.part.is_none() {
        if Bilibili::open(data)?.contains(&info.video_id)? {
            return Ok(VideoOutcome::Existing);
        }
        return placeholder(data, &info, attempt).await;
    }
    let part = link.part.unwrap_or(1);
    if part > info.part_count {
        return Err("B 站分集序号越界".into());
    }
    if Bilibili::open(data)?.contains_part(&info.video_id, part)? {
        return Ok(VideoOutcome::Existing);
    }
    let id = platform::video_id(&info.video_id, part)?;
    let transcript =
        platform::transcript_with_policy(&id, Some(&info.channel_id), policy, use_gpu).await?;
    archive(data, &info, part, &transcript, attempt).await
}
async fn collect_video(
    data: &Path,
    info: VideoInfo,
    channel_id: &str,
    window: Window,
    attempt: ArchiveAttempt,
    work: &Work<'_, impl Fn()>,
) -> ImportResult<VideoOutcome> {
    verify_video(&info, &info.video_id, Some(channel_id))?;
    if let Some(reason) = excluded(info.eligibility) {
        return Ok(VideoOutcome::Excluded(reason));
    }
    if !window.contains(published_day(&info)?) {
        return Err("视频发布日期与采集范围不符".into());
    }
    if Bilibili::open(data)?.contains(&info.video_id)? {
        return Ok(VideoOutcome::Existing);
    }
    if info.part_count > 1 {
        return placeholder(data, &info, attempt).await;
    }
    let transcript = match work
        .requests()
        .request(
            async || {
                platform::transcript_with_policy(
                    &info.video_id,
                    Some(channel_id),
                    work.policy,
                    work.use_gpu,
                )
                .await
            },
            |t| t.remote_finished,
        )
        .await
    {
        Ok(transcript) => transcript,
        Err(err) if is_excluded(err) => return Ok(VideoOutcome::Excluded(err)),
        Err(err) => return Err(err.into()),
    };
    archive(data, &info, 1, &transcript, attempt).await
}
pub(super) struct ChannelOutcome {
    pub channel_id: Option<String>,
    pub attempt: AttemptResult,
    pub retryable: bool,
}

pub(super) async fn channel(
    data: &Path,
    followed: &Follow,
    expected_channel_id: Option<&str>,
    window: Window,
    attempt: ArchiveAttempt,
    observed: &mut HashMap<String, VideoInfo>,
    work: &Work<'_, impl Fn()>,
) -> ChannelOutcome {
    let failed = |error: String, retryable, failures: Vec<VideoFailure>| ChannelOutcome {
        channel_id: None,
        attempt: result(false, failures, Some(error), false),
        retryable,
    };
    let archived = match Bilibili::open(data)
        .and_then(|store| store.archived_publications(&followed.profile.handle))
    {
        Ok(rows) => rows
            .into_iter()
            .filter_map(|(id, day)| {
                let channel_id = followed.profile.handle.clone();
                date::parse(&day).ok().map(|published| {
                    (
                        id,
                        platform::ArchivedPublication {
                            channel_id,
                            published,
                        },
                    )
                })
            })
            .collect(),
        Err(error) => return failed(error.to_string(), true, vec![]),
    };
    let scan = match platform::scan_with_policy(
        &followed.profile.url,
        platform::ScanContext {
            expected_channel_id,
            window: window.from_date..=window.to_date,
            observed,
            archived: &archived,
            progress: |found| work.scan_progress(found),
        },
        async || work.ready().await,
        &work.requests(),
        work.policy,
    )
    .await
    {
        _ if work.stopping() => {
            return ChannelOutcome {
                channel_id: None,
                attempt: interrupted(vec![], work.stop_reason().unwrap_or(USER_STOP_REASON)),
                retryable: false,
            };
        }
        Ok(scan) => scan,
        Err(error) => {
            let retryable = !matches!(
                error,
                BilibiliError::InvalidChannel
                    | BilibiliError::IdentityMismatch
                    | BilibiliError::Cancelled
            );
            return failed(error.to_string(), retryable, vec![]);
        }
    };
    let complete = scan.complete && scan.issues.is_empty();
    let reason = (!complete).then(|| {
        scan.issues.first().map_or_else(
            || BilibiliError::IncompleteList.to_string(),
            |issue| match &issue.video_id {
                Some(id) => format!(
                    "{}（{id}）：{}",
                    BilibiliError::IncompleteList,
                    issue.reason
                ),
                None => format!("{}：{}", BilibiliError::IncompleteList, issue.reason),
            },
        )
    });
    let retryable = !scan
        .issues
        .iter()
        .any(|issue| issue.reason == BilibiliError::IdentityMismatch);
    let mut failures = scan
        .issues
        .iter()
        .filter_map(|issue| {
            issue
                .video_id
                .as_deref()
                .map(|id| failure(id, issue.reason))
        })
        .collect::<Vec<_>>();
    let Some(channel_id): Option<String> =
        scan.channel_id.filter(|id| platform::valid_channel_id(id))
    else {
        // A confirmed empty Videos tab can succeed before there is any video to verify the ID.
        if complete && scan.videos.is_empty() {
            return ChannelOutcome {
                channel_id: None,
                attempt: result(true, vec![], None, false),
                retryable: false,
            };
        }
        return failed(
            reason.unwrap_or_else(|| BilibiliError::IncompleteList.to_string()),
            retryable,
            failures,
        );
    };
    let mut assessed = scan.archived_in_window;
    let total = scan.videos.len();
    work.video_progress(0, total);
    for (index, video) in scan.videos.into_iter().enumerate() {
        let id = video.video_id.clone();
        if !work.ready().await {
            return ChannelOutcome {
                channel_id: Some(channel_id),
                attempt: interrupted(failures, work.stop_reason().unwrap_or(USER_STOP_REASON)),
                retryable: false,
            };
        }
        match collect_video(data, video, &channel_id, window, attempt, work).await {
            Ok(VideoOutcome::Added | VideoOutcome::Placeholder | VideoOutcome::Existing) => {
                assessed = true
            }
            Err(_) if work.stopping() => {
                return ChannelOutcome {
                    channel_id: Some(channel_id),
                    attempt: interrupted(failures, work.stop_reason().unwrap_or(USER_STOP_REASON)),
                    retryable: false,
                }
            }
            Ok(VideoOutcome::Excluded(_)) => (),
            Err(error) => failures.push(failure(&id, error)),
        }
        work.video_progress(index + 1, total);
    }
    ChannelOutcome {
        channel_id: Some(channel_id),
        attempt: result(complete, failures, reason, assessed),
        retryable,
    }
}

impl<F: Fn()> Work<'_, F> {
    async fn info(&self, id: &str) -> Result<VideoInfo, BilibiliError> {
        self.requests()
            .request(
                async || platform::info_with_policy(id, self.policy).await,
                |_| None,
            )
            .await
    }

    pub(super) async fn observe(
        &self,
        data: &Path,
        video: &Video,
        slot_ms: Option<i64>,
    ) -> ImportResult<()> {
        let info = self.info(&video.bvid).await?;
        save_observation(data, video, &info, slot_ms)
    }
}

pub(super) fn save_observation(
    data: &Path,
    video: &Video,
    info: &VideoInfo,
    slot_ms: Option<i64>,
) -> ImportResult<()> {
    verify_video(info, &video.bvid, Some(&video.channel_id))?;
    if let Some(reason) = excluded(info.eligibility) {
        return Err(reason.into());
    }
    let measurement = snapshot(&info.metrics, slot_ms).ok_or("未取得公开互动数据，已有记录不变")?;
    Bilibili::open(data)?.save_metrics(&video.bvid, &measurement)?;
    Ok(())
}
