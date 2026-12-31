use super::JsInteger;
use crate::models::youtube;
use serde::{Deserialize, Serialize};

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct YoutubeVideoQuery {
    pub keyword: Option<String>,
    pub channel_id: Option<String>,
    pub from_date: Option<String>,
    pub to_date: Option<String>,
    #[serde(default)]
    pub favorites_only: bool,
    pub sort: Option<youtube::Sort>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

impl TryFrom<YoutubeVideoQuery> for youtube::ListQuery {
    type Error = &'static str;

    fn try_from(query: YoutubeVideoQuery) -> Result<Self, Self::Error> {
        let default = Self::default();
        if query.limit == Some(0) {
            return Err("limit 必须为正整数");
        }
        Ok(Self {
            keyword: query.keyword,
            channel_id: query.channel_id,
            from_date: query.from_date,
            to_date: query.to_date,
            favorites_only: query.favorites_only,
            sort: query.sort.unwrap_or(default.sort),
            limit: query.limit,
            offset: query.offset.unwrap_or(default.offset),
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct YoutubeVideoToolRequest {
    pub id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct YoutubeVideoDto {
    id: String,
    channel_spans: Vec<(JsInteger, JsInteger)>,
    title_spans: Vec<(JsInteger, JsInteger)>,
    channel_id: String,
    channel_name: String,
    title: String,
    url: String,
    published_date: String,
    duration_ms: Option<JsInteger>,
    favorite: bool,
    has_cover: bool,
    metrics: YoutubeLatestMetricsDto,
}

impl TryFrom<youtube::VideoSummary> for YoutubeVideoDto {
    type Error = &'static str;

    fn try_from(value: youtube::VideoSummary) -> Result<Self, Self::Error> {
        let video = value.video;
        Ok(Self {
            id: video.id,
            channel_spans: super::library::spans(value.channel_spans)?,
            title_spans: super::library::spans(value.title_spans)?,
            channel_id: video.channel_id,
            channel_name: video.channel_name,
            title: video.title,
            url: video.url,
            published_date: video.published_date,
            duration_ms: video.duration_ms.map(JsInteger::try_from).transpose()?,
            favorite: value.favorite,
            has_cover: value.has_cover,
            metrics: value.metrics.try_into()?,
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct YoutubeVideoDetailDto {
    summary: YoutubeVideoDto,
    transcript: YoutubeTranscriptDto,
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct YoutubeTranscriptDto {
    text: String,
    language: Option<String>,
    segments: Vec<YoutubeTranscriptSegmentDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct YoutubeTranscriptSegmentDto {
    start_ms: Option<JsInteger>,
    end_ms: Option<JsInteger>,
    text: String,
    append: bool,
    offsets: Vec<YoutubeTranscriptWordOffsetDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct YoutubeTranscriptWordOffsetDto {
    offset_ms: JsInteger,
    text: String,
}

impl TryFrom<youtube::VideoDetail> for YoutubeVideoDetailDto {
    type Error = &'static str;

    fn try_from(value: youtube::VideoDetail) -> Result<Self, Self::Error> {
        let transcript = value.transcript;
        Ok(Self {
            summary: value.summary.try_into()?,
            transcript: YoutubeTranscriptDto {
                text: transcript.text,
                language: transcript.language,
                segments: transcript
                    .segments
                    .into_iter()
                    .map(|segment| {
                        Ok(YoutubeTranscriptSegmentDto {
                            start_ms: segment.start_ms.map(JsInteger::try_from).transpose()?,
                            end_ms: segment.end_ms.map(JsInteger::try_from).transpose()?,
                            text: segment.text,
                            append: segment.append,
                            offsets: segment
                                .offsets
                                .into_iter()
                                .map(|offset| {
                                    Ok(YoutubeTranscriptWordOffsetDto {
                                        offset_ms: offset.offset_ms.try_into()?,
                                        text: offset.text,
                                    })
                                })
                                .collect::<Result<_, Self::Error>>()?,
                        })
                    })
                    .collect::<Result<_, Self::Error>>()?,
            },
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct YoutubeLatestMetricsDto {
    views: Option<YoutubeMetricValueDto>,
    likes: Option<YoutubeMetricValueDto>,
    comments: Option<YoutubeMetricValueDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct YoutubeMetricValueDto {
    count: String,
    observed_ms: JsInteger,
}

impl TryFrom<youtube::MetricValue> for YoutubeMetricValueDto {
    type Error = &'static str;

    fn try_from(value: youtube::MetricValue) -> Result<Self, Self::Error> {
        Ok(Self {
            count: value.count.to_string(),
            observed_ms: value.observed_ms.try_into()?,
        })
    }
}

impl TryFrom<youtube::LatestMetrics> for YoutubeLatestMetricsDto {
    type Error = &'static str;

    fn try_from(value: youtube::LatestMetrics) -> Result<Self, Self::Error> {
        Ok(Self {
            views: value
                .views
                .map(YoutubeMetricValueDto::try_from)
                .transpose()?,
            likes: value
                .likes
                .map(YoutubeMetricValueDto::try_from)
                .transpose()?,
            comments: value
                .comments
                .map(YoutubeMetricValueDto::try_from)
                .transpose()?,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct YoutubeMetricHistoryDto {
    latest: YoutubeLatestMetricsDto,
    snapshots: Vec<YoutubeMetricSnapshotDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct YoutubeMetricSnapshotDto {
    observed_ms: JsInteger,
    values: YoutubeMetricCountsDto,
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct YoutubeMetricCountsDto {
    views: Option<String>,
    likes: Option<String>,
    comments: Option<String>,
}

impl TryFrom<youtube::MetricHistory> for YoutubeMetricHistoryDto {
    type Error = &'static str;

    fn try_from(value: youtube::MetricHistory) -> Result<Self, Self::Error> {
        Ok(Self {
            latest: value.latest.try_into()?,
            snapshots: value
                .snapshots
                .into_iter()
                .map(|snapshot| {
                    Ok(YoutubeMetricSnapshotDto {
                        observed_ms: snapshot.observed_ms.try_into()?,
                        values: YoutubeMetricCountsDto {
                            views: snapshot.values.views.map(|count| count.to_string()),
                            likes: snapshot.values.likes.map(|count| count.to_string()),
                            comments: snapshot.values.comments.map(|count| count.to_string()),
                        },
                    })
                })
                .collect::<Result<_, Self::Error>>()?,
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct YoutubeTaskDto {
    id: JsInteger,
    kind: youtube::TaskKind,
    trigger: youtube::TaskTrigger,
    source_task_id: Option<JsInteger>,
    planned_ms: Option<JsInteger>,
    started_ms: JsInteger,
    ended_ms: Option<JsInteger>,
    status: youtube::TaskStatus,
    stopped: bool,
    added: u32,
    error: Option<String>,
    unresolved: u32,
    resolved: bool,
}

impl TryFrom<youtube::Task> for YoutubeTaskDto {
    type Error = &'static str;

    fn try_from(value: youtube::Task) -> Result<Self, Self::Error> {
        let stopped = value.was_stopped();
        Ok(Self {
            id: value.id.try_into()?,
            kind: value.kind,
            trigger: value.trigger,
            source_task_id: value.source_task_id.map(JsInteger::try_from).transpose()?,
            planned_ms: value.planned_ms.map(JsInteger::try_from).transpose()?,
            started_ms: value.started_ms.try_into()?,
            ended_ms: value.ended_ms.map(JsInteger::try_from).transpose()?,
            status: value.status,
            stopped,
            added: value.added,
            error: value.error,
            unresolved: value.unresolved,
            resolved: value.resolved,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct YoutubeTaskDetailsDto {
    task: YoutubeTaskDto,
    attempts: Vec<YoutubeAttemptDto>,
    run: Option<youtube::RunState>,
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct YoutubeAttemptDto {
    restrictions: Vec<YoutubeRestrictionEventDto>,
    sequence: JsInteger,
    target: YoutubeAttemptTargetDto,
    result: YoutubeAttemptResultDto,
    resolved: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct YoutubeAttemptTargetDto {
    stage: youtube::AttemptStage,
    account_id: Option<JsInteger>,
    channel_id: Option<String>,
    video_id: Option<String>,
    name: String,
    window: Option<YoutubeWindowDto>,
    automatic_retry: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct YoutubeWindowDto {
    from_date: String,
    to_date: String,
}

impl From<youtube::Window> for YoutubeWindowDto {
    fn from(value: youtube::Window) -> Self {
        Self {
            from_date: value.from_date.to_string(),
            to_date: value.to_date.to_string(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct YoutubeAttemptResultDto {
    status: youtube::AttemptStatus,
    added: u32,
    complete_scan: bool,
    failures: Vec<YoutubeVideoFailureDto>,
    reason: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct YoutubeVideoFailureDto {
    video_id: String,
    reason: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct YoutubeRestrictionEventDto {
    at_ms: JsInteger,
    reason: youtube::Restriction,
    paused: bool,
}

impl TryFrom<youtube::Attempt> for YoutubeAttemptDto {
    type Error = &'static str;

    fn try_from(value: youtube::Attempt) -> Result<Self, Self::Error> {
        let target = value.target;
        let result = value.result;
        Ok(Self {
            sequence: value.sequence.try_into()?,
            restrictions: value
                .restrictions
                .into_iter()
                .map(|event| {
                    Ok(YoutubeRestrictionEventDto {
                        at_ms: event.at_ms.try_into()?,
                        reason: event.reason,
                        paused: event.paused,
                    })
                })
                .collect::<Result<_, &'static str>>()?,
            target: YoutubeAttemptTargetDto {
                stage: target.stage,
                account_id: target.account_id.map(JsInteger::try_from).transpose()?,
                channel_id: target.channel_id,
                video_id: target.video_id,
                name: target.name,
                window: target.window.map(YoutubeWindowDto::from),
                automatic_retry: target.automatic_retry,
            },
            result: YoutubeAttemptResultDto {
                status: result.status,
                added: result.added,
                complete_scan: result.complete_scan,
                failures: result
                    .failures
                    .into_iter()
                    .map(|failure| YoutubeVideoFailureDto {
                        video_id: failure.video_id,
                        reason: failure.reason,
                    })
                    .collect(),
                reason: result.reason,
            },
            resolved: value.resolved,
        })
    }
}

impl TryFrom<(youtube::TaskDetails, Option<youtube::RunState>)> for YoutubeTaskDetailsDto {
    type Error = &'static str;

    fn try_from(
        (value, run): (youtube::TaskDetails, Option<youtube::RunState>),
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            task: value.task.try_into()?,
            run,
            attempts: value
                .attempts
                .into_iter()
                .map(YoutubeAttemptDto::try_from)
                .collect::<Result<_, _>>()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // youtube_details(taskId) exposes cooldown as a live phase. It is not a manual
    // restriction pause, does not change the persisted task status, and may retain video progress.
    #[test]
    fn ipc_export_youtube_run_distinguishes_cooldown_from_restricted_pause() {
        let details = youtube::TaskDetails {
            task: youtube::Task {
                id: 1,
                kind: youtube::TaskKind::Channels,
                trigger: youtube::TaskTrigger::Scheduled,
                source_task_id: None,
                planned_ms: Some(100),
                started_ms: 101,
                ended_ms: None,
                status: youtube::TaskStatus::Running,
                added: 1,
                error: None,
                unresolved: 0,
                resolved: false,
            },
            attempts: vec![],
        };
        // Channel discovery reports only eligible candidates; totals are known after scanning.
        for (run, wire) in [
            (
                Some(youtube::RunState {
                    phase: youtube::RunPhase::Running,
                    restricted: false,
                    restriction: None,
                    videos: Some(youtube::VideoProgress::Scan { found: 0 }),
                }),
                json!({"phase": "running", "restricted": false, "restriction": null, "videos": {"phase": "scan", "found": 0}}),
            ),
            (
                Some(youtube::RunState {
                    phase: youtube::RunPhase::Cooldown,
                    restricted: false,
                    restriction: Some(youtube::Restriction::Http429),
                    videos: Some(youtube::VideoProgress::Process { done: 1, total: 2 }),
                }),
                json!({"phase": "cooldown", "restricted": false, "restriction": "http429", "videos": {"phase": "process", "done": 1, "total": 2}}),
            ),
            (
                Some(youtube::RunState {
                    phase: youtube::RunPhase::Paused,
                    restricted: true,
                    restriction: Some(youtube::Restriction::HumanVerification),
                    videos: None,
                }),
                json!({"phase": "paused", "restricted": true, "restriction": "humanVerification", "videos": null}),
            ),
            (None, json!(null)),
        ] {
            let dto = YoutubeTaskDetailsDto::try_from((details.clone(), run)).unwrap();
            let json = serde_json::to_value(dto).unwrap();
            assert_eq!(json["task"]["status"], "running");
            assert_eq!(json.get("run"), Some(&wire));
        }
    }
}
