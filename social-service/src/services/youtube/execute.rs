use super::{
    date,
    tasks::{
        pacing::{Pacing, PacingConfig},
        Work,
    },
    Youtube,
};
use crate::{
    models::{
        account::Follow,
        youtube::{
            AttemptResult, AttemptStatus, MetricSnapshot, Metrics, Transcript, TranscriptSegment,
            TranscriptWordOffset, Video, VideoFailure, Window, USER_STOP_REASON,
        },
        ImportResult,
    },
    platforms::youtube::{self as platform, Eligibility, VideoInfo, YoutubeError},
    services::account,
};
use std::{collections::HashMap, path::Path};
use tokio::time::{sleep_until, Instant};

#[derive(Clone, Copy)]
pub(super) struct ArchiveAttempt {
    pub key: (i64, i64),
    pub planned_ms: Option<i64>,
}

pub(super) enum VideoOutcome {
    Added,
    Existing,
    Excluded(YoutubeError),
}

pub(super) fn excluded(eligibility: Eligibility) -> Option<YoutubeError> {
    match eligibility {
        Eligibility::Unsupported => Some(YoutubeError::UnsupportedVideo),
        Eligibility::NotPublished => Some(YoutubeError::NotPublished),
        Eligibility::Normal | Eligibility::Unconfirmed => None,
    }
}

fn is_excluded(error: YoutubeError) -> bool {
    matches!(
        error,
        YoutubeError::UnsupportedVideo
            | YoutubeError::NotPublished
            | YoutubeError::PrivateOrMembersOnly
    )
}

pub(super) fn result(
    complete_scan: bool,
    failures: Vec<VideoFailure>,
    reason: Option<String>,
    assessed: bool,
) -> AttemptResult {
    let status = if failures.is_empty() && reason.is_none() {
        AttemptStatus::Success
    } else if assessed {
        AttemptStatus::Partial
    } else {
        AttemptStatus::Failed
    };
    AttemptResult {
        status,
        added: 0, // The repository counts actual inserts in the archive transaction.
        complete_scan,
        failures,
        reason,
    }
}

fn interrupted(failures: Vec<VideoFailure>, reason: &str) -> AttemptResult {
    AttemptResult {
        status: AttemptStatus::Interrupted,
        added: 0,
        complete_scan: false,
        failures,
        reason: Some(reason.into()),
    }
}

fn failure(id: &str, error: impl std::fmt::Display) -> VideoFailure {
    VideoFailure {
        video_id: id.to_owned(),
        reason: error.to_string(),
    }
}

fn snapshot(metrics: &platform::Metrics, planned_ms: Option<i64>) -> Option<MetricSnapshot> {
    let exact = |n: Option<u64>| n.and_then(|count| i64::try_from(count).ok());
    let values = Metrics {
        views: exact(metrics.view_count),
        likes: exact(metrics.like_count),
        comments: exact(metrics.comment_count),
    };
    if values.is_empty() {
        return None;
    }
    let observed_date = match planned_ms {
        Some(_) => Some(date::local_day(metrics.observed_ms).ok()?),
        None => None,
    };
    Some(MetricSnapshot {
        observed_ms: metrics.observed_ms,
        planned_ms,
        observed_date,
        values,
    })
}

fn verify_video(info: &VideoInfo, id: &str, channel_id: Option<&str>) -> Result<(), YoutubeError> {
    if !platform::valid_video_id(id)
        || info.video_id != id
        || !platform::valid_channel_id(&info.channel_id)
        || channel_id.is_some_and(|expected| info.channel_id != expected)
    {
        return Err(YoutubeError::IdentityMismatch);
    }
    Ok(())
}

fn published_day(info: &VideoInfo) -> ImportResult<chrono::NaiveDate> {
    let value = info
        .published_date
        .as_deref()
        .ok_or(YoutubeError::PublicationTimeMissing)?;
    date::parse(value)
}

fn material(
    transcript: &platform::Transcript,
    info: Option<&VideoInfo>,
) -> ImportResult<(Video, Transcript)> {
    let video = &transcript.video;
    if video.eligibility != Eligibility::Normal {
        return Err(YoutubeError::UnconfirmedVideo.into());
    }
    if transcript.text.trim().is_empty() {
        return Err(YoutubeError::TranscriptFailed.into());
    }
    let duration_ms = video
        .duration_seconds
        .or_else(|| info.and_then(|i| i.duration_seconds))
        .and_then(|value| {
            let ms = (value * 1_000.0).round();
            (ms.is_finite() && ms >= 0.0 && ms < i64::MAX as f64).then_some(ms as i64)
        });
    let material = Video {
        id: video.video_id.clone(),
        channel_id: video.channel_id.clone(),
        channel_handle_key: info.and_then(|i| i.channel_handle_key.clone()),
        channel_name: video.channel_name.clone(),
        title: video.title.clone(),
        url: platform::video_url(&video.video_id)?,
        published_date: date::parse(
            video
                .published_date
                .as_deref()
                .or_else(|| info.and_then(|i| i.published_date.as_deref()))
                .ok_or(YoutubeError::PublicationTimeMissing)?,
        )?
        .to_string(),
        duration_ms,
    };
    let text = Transcript {
        text: transcript.text.clone(),
        language: transcript.language.clone(),
        segments: transcript
            .segments
            .iter()
            .map(|segment| TranscriptSegment {
                start_ms: segment.start_ms,
                end_ms: segment.end_ms,
                text: segment.text.clone(),
                append: segment.append,
                offsets: segment
                    .offsets
                    .iter()
                    .map(|offset| TranscriptWordOffset {
                        offset_ms: offset.offset_ms,
                        text: offset.text.clone(),
                    })
                    .collect(),
            })
            .collect(),
    };
    Ok((material, text))
}

pub(super) async fn collect_link(
    data: &Path,
    id: &str,
    key: (i64, i64),
    po_token: &platform::PoTokenPolicy,
    use_gpu: bool,
) -> ImportResult<VideoOutcome> {
    if Youtube::open(data)?.contains(id)? {
        return Ok(VideoOutcome::Existing);
    }
    // The transcript command confirms eligibility and owns the subtitle/audio fallback.
    let transcript = match platform::transcript_with_policy(id, None, po_token, use_gpu).await {
        Ok(transcript) => transcript,
        Err(err) if is_excluded(err) => return Ok(VideoOutcome::Excluded(err)),
        Err(err) => return Err(err.into()),
    };
    verify_video(&transcript.video, id, None)?;
    // Single-link requests are not retried, but an optional second request is paced.
    let pacing = Pacing::new(PacingConfig::for_run());
    pacing.finished(
        transcript.remote_finished.unwrap_or_else(Instant::now),
        true,
    );
    if let Some(deadline) = pacing.request_deadline().filter(|t| *t > Instant::now()) {
        let mut exiting = platform::ytd_exit_signal();
        tokio::select! {
            biased;
            _ = exiting.wait_for(|exit| *exit) => return Err(YoutubeError::Cancelled.into()),
            _ = sleep_until(deadline) => (),
        }
    }
    let info = platform::info_with_policy(id, po_token)
        .await
        .ok()
        .filter(|i| {
            verify_video(i, id, Some(&transcript.video.channel_id)).is_ok()
                && excluded(i.eligibility).is_none()
        });
    let (video, text) = material(&transcript, info.as_ref())?;
    archive_video(
        data,
        &transcript,
        info.as_ref(),
        video,
        text,
        ArchiveAttempt {
            key,
            planned_ms: None,
        },
    )
    .await
}

async fn collect_video(
    data: &Path,
    info: VideoInfo,
    channel_id: &str,
    window: Window,
    attempt: ArchiveAttempt,
    work: &Work<'_, impl Fn()>,
) -> ImportResult<VideoOutcome> {
    let id = &info.video_id;
    verify_video(&info, id, Some(channel_id))?;
    if let Some(reason) = excluded(info.eligibility) {
        return Ok(VideoOutcome::Excluded(reason));
    }
    if !window.contains(published_day(&info)?) {
        return Err("视频发布日期与本次扫描范围不符".into());
    }
    if Youtube::open(data)?.contains(id)? {
        return Ok(VideoOutcome::Existing);
    }
    let transcript = match work
        .requests()
        .request(
            async || {
                platform::transcript_with_policy(id, Some(channel_id), work.po_token, work.use_gpu)
                    .await
            },
            |transcript| transcript.remote_finished,
        )
        .await
    {
        Ok(transcript) => transcript,
        Err(err) if is_excluded(err) => return Ok(VideoOutcome::Excluded(err)),
        Err(err) => return Err(err.into()),
    };
    verify_video(&transcript.video, id, Some(channel_id))?;
    let (video, text) = material(&transcript, Some(&info))?;
    if !window.contains(date::parse(&video.published_date)?) {
        return Err("视频发布日期与本次扫描范围不符".into());
    }
    archive_video(data, &transcript, Some(&info), video, text, attempt).await
}

async fn archive_video(
    data: &Path,
    transcript: &platform::Transcript,
    info: Option<&VideoInfo>,
    video: Video,
    text: Transcript,
    attempt: ArchiveAttempt,
) -> ImportResult<VideoOutcome> {
    let reading = &transcript.video;
    let mut observations = info
        .into_iter()
        .map(|i| &i.metrics)
        .chain(std::iter::once(&reading.metrics))
        .collect::<Vec<_>>();
    observations.sort_by_key(|m| m.observed_ms);
    let mut slot = attempt.planned_ms;
    // Keep both actual observations. Only the newest valid reading claims the slot.
    let mut interactions = observations
        .into_iter()
        .rev()
        .filter_map(|m| {
            let result = snapshot(m, slot);
            if result.is_some() {
                slot = None;
            }
            result
        })
        .collect::<Vec<_>>();
    interactions.reverse();
    let cover_info = info
        .filter(|_| reading.thumbnail_url.is_none())
        .unwrap_or(reading);
    let image = platform::cover(cover_info).await;
    if Youtube::open(data)?.archive_for_attempt(
        &video,
        &text,
        image.as_deref(),
        &interactions,
        Some(attempt.key),
    )? {
        Ok(VideoOutcome::Added)
    } else {
        Ok(VideoOutcome::Existing)
    }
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
    let archived = match Youtube::open(data)
        .and_then(|store| store.archived_publications(expected_channel_id))
    {
        Ok(rows) => rows
            .into_iter()
            .filter_map(|(id, channel_id, day)| {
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
        work.po_token,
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
                YoutubeError::InvalidChannel
                    | YoutubeError::IdentityMismatch
                    | YoutubeError::Cancelled
            );
            return failed(error.to_string(), retryable, vec![]);
        }
    };
    let complete = scan.complete && scan.issues.is_empty();
    let reason = (!complete).then(|| {
        scan.issues.first().map_or_else(
            || YoutubeError::IncompleteList.to_string(),
            |issue| match &issue.video_id {
                Some(id) => format!("{}（{id}）：{}", YoutubeError::IncompleteList, issue.reason),
                None => format!("{}：{}", YoutubeError::IncompleteList, issue.reason),
            },
        )
    });
    let retryable = !scan
        .issues
        .iter()
        .any(|issue| issue.reason == YoutubeError::IdentityMismatch);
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
            reason.unwrap_or_else(|| YoutubeError::IncompleteList.to_string()),
            retryable,
            failures,
        );
    };
    if let Err(error) = account::bind_youtube_channel(data, followed.id, &channel_id) {
        return failed(error.to_string(), false, failures);
    }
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
            Ok(VideoOutcome::Added | VideoOutcome::Existing) => assessed = true,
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
    async fn info(&self, id: &str) -> Result<VideoInfo, YoutubeError> {
        self.requests()
            .request(
                async || platform::info_with_policy(id, self.po_token).await,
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
        let info = self.info(&video.id).await?;
        save_observation(data, video, &info, slot_ms)
    }
}

pub(super) fn save_observation(
    data: &Path,
    video: &Video,
    info: &VideoInfo,
    slot_ms: Option<i64>,
) -> ImportResult<()> {
    verify_video(info, &video.id, Some(&video.channel_id))?;
    if let Some(reason) = excluded(info.eligibility) {
        return Err(reason.into());
    }
    let measurement = snapshot(&info.metrics, slot_ms).ok_or("未取得公开互动数据，已有记录不变")?;
    Youtube::open(data)?.save_metrics(&video.id, &measurement)?;
    Ok(())
}
