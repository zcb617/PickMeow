//! B 站 IPC and read-only part projections; independent of YouTube contracts.
use super::JsInteger;
use crate::models::bilibili;
use serde::{Deserialize, Serialize};

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct BilibiliVideoQuery {
    pub keyword: Option<String>,
    pub channel_id: Option<String>,
    pub from_date: Option<String>,
    pub to_date: Option<String>,
    #[serde(default)]
    pub favorites_only: bool,
    pub sort: Option<bilibili::Sort>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

impl TryFrom<BilibiliVideoQuery> for bilibili::ListQuery {
    type Error = &'static str;

    fn try_from(query: BilibiliVideoQuery) -> Result<Self, Self::Error> {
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
pub struct BilibiliVideoToolRequest {
    pub id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct BilibiliVideoDto {
    bvid: String,
    part_count: u32,
    collected_parts: u32,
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
    metrics: BilibiliLatestMetricsDto,
}

impl TryFrom<bilibili::VideoSummary> for BilibiliVideoDto {
    type Error = &'static str;

    fn try_from(value: bilibili::VideoSummary) -> Result<Self, Self::Error> {
        let video = value.video;
        Ok(Self {
            bvid: video.bvid,
            part_count: video.part_count,
            collected_parts: value.collected_parts,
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
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct BilibiliLatestMetricsDto {
    views: Option<BilibiliMetricValueDto>,
    likes: Option<BilibiliMetricValueDto>,
    comments: Option<BilibiliMetricValueDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct BilibiliMetricValueDto {
    count: String,
    observed_ms: JsInteger,
}

impl TryFrom<bilibili::MetricValue> for BilibiliMetricValueDto {
    type Error = &'static str;

    fn try_from(value: bilibili::MetricValue) -> Result<Self, Self::Error> {
        Ok(Self {
            count: value.count.to_string(),
            observed_ms: value.observed_ms.try_into()?,
        })
    }
}

impl TryFrom<bilibili::LatestMetrics> for BilibiliLatestMetricsDto {
    type Error = &'static str;

    fn try_from(value: bilibili::LatestMetrics) -> Result<Self, Self::Error> {
        Ok(Self {
            views: value
                .views
                .map(BilibiliMetricValueDto::try_from)
                .transpose()?,
            likes: value
                .likes
                .map(BilibiliMetricValueDto::try_from)
                .transpose()?,
            comments: value
                .comments
                .map(BilibiliMetricValueDto::try_from)
                .transpose()?,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct BilibiliMetricHistoryDto {
    latest: BilibiliLatestMetricsDto,
    snapshots: Vec<BilibiliMetricSnapshotDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct BilibiliMetricSnapshotDto {
    observed_ms: JsInteger,
    values: BilibiliMetricCountsDto,
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct BilibiliMetricCountsDto {
    views: Option<String>,
    likes: Option<String>,
    comments: Option<String>,
}

impl TryFrom<bilibili::MetricHistory> for BilibiliMetricHistoryDto {
    type Error = &'static str;

    fn try_from(value: bilibili::MetricHistory) -> Result<Self, Self::Error> {
        Ok(Self {
            latest: value.latest.try_into()?,
            snapshots: value
                .snapshots
                .into_iter()
                .map(|snapshot| {
                    Ok(BilibiliMetricSnapshotDto {
                        observed_ms: snapshot.observed_ms.try_into()?,
                        values: BilibiliMetricCountsDto {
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
pub struct BilibiliTaskDto {
    id: JsInteger,
    kind: bilibili::TaskKind,
    trigger: bilibili::TaskTrigger,
    source_task_id: Option<JsInteger>,
    planned_ms: Option<JsInteger>,
    started_ms: JsInteger,
    ended_ms: Option<JsInteger>,
    status: bilibili::TaskStatus,
    stopped: bool,
    added: u32,
    placeholders_added: u32,
    error: Option<String>,
    unresolved: u32,
    resolved: bool,
}

impl TryFrom<bilibili::Task> for BilibiliTaskDto {
    type Error = &'static str;

    fn try_from(value: bilibili::Task) -> Result<Self, Self::Error> {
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
            placeholders_added: value.placeholders_added,
            error: value.error,
            unresolved: value.unresolved,
            resolved: value.resolved,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct BilibiliTaskDetailsDto {
    task: BilibiliTaskDto,
    attempts: Vec<BilibiliAttemptDto>,
    run: Option<BilibiliRunStateDto>,
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct BilibiliAttemptDto {
    restrictions: Vec<BilibiliRestrictionEventDto>,
    sequence: JsInteger,
    target: BilibiliAttemptTargetDto,
    result: BilibiliAttemptResultDto,
    resolved: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct BilibiliAttemptTargetDto {
    stage: bilibili::AttemptStage,
    account_id: Option<JsInteger>,
    channel_id: Option<String>,
    video_id: Option<String>,
    name: String,
    window: Option<BilibiliWindowDto>,
    automatic_retry: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct BilibiliWindowDto {
    from_date: String,
    to_date: String,
}

impl From<bilibili::Window> for BilibiliWindowDto {
    fn from(value: bilibili::Window) -> Self {
        Self {
            from_date: value.from_date.to_string(),
            to_date: value.to_date.to_string(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct BilibiliAttemptResultDto {
    status: bilibili::AttemptStatus,
    added: u32,
    placeholders_added: u32,
    complete_scan: bool,
    failures: Vec<BilibiliVideoFailureDto>,
    reason: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct BilibiliVideoFailureDto {
    video_id: String,
    reason: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct BilibiliRestrictionEventDto {
    at_ms: JsInteger,
    reason: bilibili::Restriction,
    paused: bool,
}

impl TryFrom<bilibili::Attempt> for BilibiliAttemptDto {
    type Error = &'static str;

    fn try_from(value: bilibili::Attempt) -> Result<Self, Self::Error> {
        let target = value.target;
        let result = value.result;
        Ok(Self {
            sequence: value.sequence.try_into()?,
            restrictions: value
                .restrictions
                .into_iter()
                .map(|event| {
                    Ok(BilibiliRestrictionEventDto {
                        at_ms: event.at_ms.try_into()?,
                        reason: event.reason,
                        paused: event.paused,
                    })
                })
                .collect::<Result<_, &'static str>>()?,
            target: BilibiliAttemptTargetDto {
                stage: target.stage,
                account_id: target.account_id.map(JsInteger::try_from).transpose()?,
                channel_id: target.channel_id,
                video_id: target.video_id,
                name: target.name,
                window: target.window.map(BilibiliWindowDto::from),
                automatic_retry: target.automatic_retry,
            },
            result: BilibiliAttemptResultDto {
                status: result.status,
                added: result.added,
                placeholders_added: result.placeholders_added,
                complete_scan: result.complete_scan,
                failures: result
                    .failures
                    .into_iter()
                    .map(|failure| BilibiliVideoFailureDto {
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

/// Read-only run state. The cooldown deadline is Unix milliseconds, never a guessed UI timer.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct BilibiliRunStateDto {
    phase: bilibili::RunPhase,
    restricted: bool,
    restriction: Option<bilibili::Restriction>,
    videos: Option<bilibili::VideoProgress>,
    cooldown_until_ms: Option<JsInteger>,
}

impl TryFrom<bilibili::RunState> for BilibiliRunStateDto {
    type Error = &'static str;
    fn try_from(value: bilibili::RunState) -> Result<Self, Self::Error> {
        Ok(Self {
            phase: value.phase,
            restricted: value.restricted,
            restriction: value.restriction,
            videos: value.videos,
            cooldown_until_ms: value
                .cooldown_until_ms
                .map(JsInteger::try_from)
                .transpose()?,
        })
    }
}

impl TryFrom<(bilibili::TaskDetails, Option<bilibili::RunState>)> for BilibiliTaskDetailsDto {
    type Error = &'static str;

    fn try_from(
        (value, run): (bilibili::TaskDetails, Option<bilibili::RunState>),
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            task: value.task.try_into()?,
            run: run.map(BilibiliRunStateDto::try_from).transpose()?,
            attempts: value
                .attempts
                .into_iter()
                .map(BilibiliAttemptDto::try_from)
                .collect::<Result<_, _>>()?,
        })
    }
}

/// Preview resolves a UID without following or downloading an avatar.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct BilibiliProfileDto {
    channel_id: String,
    name: String,
    url: String,
}
impl From<bilibili::ChannelProfile> for BilibiliProfileDto {
    fn from(value: bilibili::ChannelProfile) -> Self {
        Self {
            url: format!("https://space.bilibili.com/{}", value.channel_id),
            channel_id: value.channel_id,
            name: value.name,
        }
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct BilibiliChannelDto {
    id: String,
    name: String,
}
impl From<bilibili::Channel> for BilibiliChannelDto {
    fn from(value: bilibili::Channel) -> Self {
        Self {
            id: value.id,
            name: value.name,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct BilibiliVideoDetailDto {
    summary: BilibiliVideoDto,
    /// Complete directory, including uncollected parts, in ascending part order.
    parts: Vec<BilibiliPartDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct BilibiliPartDto {
    part: u32,
    video_id: String,
    part_title: String,
    source_url: String,
    duration_ms: Option<JsInteger>,
    /// Unix milliseconds; null means this part has not been collected.
    collected_ms: Option<JsInteger>,
    collected: bool,
    transcript: Option<String>,
    language: Option<String>,
    segments: Vec<BilibiliTranscriptSegmentDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct BilibiliTranscriptSegmentDto {
    start_ms: Option<JsInteger>,
    end_ms: Option<JsInteger>,
    text: String,
    append: bool,
    offsets: Vec<BilibiliTranscriptWordOffsetDto>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct BilibiliTranscriptWordOffsetDto {
    offset_ms: JsInteger,
    text: String,
}

impl TryFrom<bilibili::TranscriptSegment> for BilibiliTranscriptSegmentDto {
    type Error = &'static str;
    fn try_from(value: bilibili::TranscriptSegment) -> Result<Self, Self::Error> {
        Ok(Self {
            start_ms: value.start_ms.map(JsInteger::try_from).transpose()?,
            end_ms: value.end_ms.map(JsInteger::try_from).transpose()?,
            text: value.text,
            append: value.append,
            offsets: value
                .offsets
                .into_iter()
                .map(|offset| {
                    Ok(BilibiliTranscriptWordOffsetDto {
                        offset_ms: offset.offset_ms.try_into()?,
                        text: offset.text,
                    })
                })
                .collect::<Result<_, Self::Error>>()?,
        })
    }
}
impl TryFrom<bilibili::VideoPart> for BilibiliPartDto {
    type Error = &'static str;
    fn try_from(value: bilibili::VideoPart) -> Result<Self, Self::Error> {
        let (transcript, language, segments) = match value.transcript {
            Some(text) => (Some(text.text), text.language, text.segments),
            None => (None, None, vec![]),
        };
        Ok(Self {
            part: value.part.part,
            video_id: value.video_id,
            part_title: value.part.title,
            source_url: value.part.url,
            duration_ms: value
                .part
                .duration_ms
                .map(JsInteger::try_from)
                .transpose()?,
            collected_ms: value.collected_ms.map(JsInteger::try_from).transpose()?,
            collected: value.collected_ms.is_some(),
            transcript,
            language,
            segments: segments
                .into_iter()
                .map(TryInto::try_into)
                .collect::<Result<_, _>>()?,
        })
    }
}
impl TryFrom<bilibili::VideoDetail> for BilibiliVideoDetailDto {
    type Error = &'static str;
    fn try_from(value: bilibili::VideoDetail) -> Result<Self, Self::Error> {
        Ok(Self {
            summary: value.summary.try_into()?,
            parts: value
                .parts
                .into_iter()
                .map(TryInto::try_into)
                .collect::<Result<_, _>>()?,
        })
    }
}

/// AI metadata is per collected part, not per desktop card. No transcript or local paths.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BilibiliCollectedPartDto {
    video_id: String,
    bvid: String,
    part: u32,
    part_title: String,
    title: String,
    channel_id: String,
    channel_name: String,
    published_date: String,
    source_url: String,
    duration_ms: Option<JsInteger>,
    collected_ms: JsInteger,
    views: Option<String>,
    likes: Option<String>,
    comments: Option<String>,
}
impl TryFrom<bilibili::CollectedPart> for BilibiliCollectedPartDto {
    type Error = &'static str;
    fn try_from(value: bilibili::CollectedPart) -> Result<Self, Self::Error> {
        let video = value.summary.video;
        let metrics = value.summary.metrics;
        Ok(Self {
            video_id: value.video_id,
            bvid: video.bvid,
            part: value.part.part,
            part_title: value.part.title,
            title: video.title,
            channel_id: video.channel_id,
            channel_name: video.channel_name,
            published_date: video.published_date,
            source_url: value.part.url,
            duration_ms: value
                .part
                .duration_ms
                .map(JsInteger::try_from)
                .transpose()?,
            collected_ms: value.collected_ms.try_into()?,
            views: metrics.views.map(|v| v.count.to_string()),
            likes: metrics.likes.map(|v| v.count.to_string()),
            comments: metrics.comments.map(|v| v.count.to_string()),
        })
    }
}
#[derive(Serialize)]
pub struct BilibiliCollectedDetailDto {
    summary: BilibiliCollectedPartDto,
    transcript: BilibiliTranscriptDto,
}
#[derive(Serialize)]
struct BilibiliTranscriptDto {
    text: String,
    language: Option<String>,
    segments: Vec<BilibiliTranscriptSegmentDto>,
}
impl TryFrom<bilibili::PartDetail> for BilibiliCollectedDetailDto {
    type Error = &'static str;
    fn try_from(value: bilibili::PartDetail) -> Result<Self, Self::Error> {
        Ok(Self {
            summary: value.part.try_into()?,
            transcript: BilibiliTranscriptDto {
                text: value.transcript.text,
                language: value.transcript.language,
                segments: value
                    .transcript
                    .segments
                    .into_iter()
                    .map(TryInto::try_into)
                    .collect::<Result<_, _>>()?,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    const MAX: i64 = (1 << 53) - 1;
    fn summary() -> bilibili::VideoSummary {
        bilibili::VideoSummary {
            video: bilibili::Video {
                bvid: "BV0000000001".into(),
                channel_id: "123".into(),
                channel_name: "合成UP主".into(),
                title: "合成标题".into(),
                url: "https://www.bilibili.com/video/BV0000000001".into(),
                published_date: "2026-05-02".into(),
                duration_ms: Some(MAX),
                part_count: 3,
            },
            channel_spans: vec![(0, 2)],
            title_spans: vec![],
            favorite: false,
            has_cover: false,
            collected_parts: 0,
            metrics: bilibili::LatestMetrics {
                views: Some(bilibili::MetricValue {
                    count: i64::MAX,
                    observed_ms: MAX,
                }),
                likes: None,
                comments: None,
            },
        }
    }
    #[test]
    fn ipc_bilibili_dto_preserves_nulls_strings_and_safe_integer_boundaries() {
        let dto = serde_json::to_value(BilibiliVideoDto::try_from(summary()).unwrap()).unwrap();
        assert_eq!(dto["durationMs"], MAX);
        assert_eq!(
            dto["metrics"]["views"],
            json!({"count":i64::MAX.to_string(),"observedMs":MAX})
        );
        assert_eq!(dto["partCount"], 3);
        assert_eq!(dto["collectedParts"], 0);
        assert!(dto.get("transcript").is_none());
        let mut invalid = summary();
        invalid.video.duration_ms = Some(MAX + 1);
        assert!(BilibiliVideoDto::try_from(invalid).is_err());
        let mut invalid = summary();
        invalid.metrics.views.as_mut().unwrap().observed_ms = MAX + 1;
        assert!(BilibiliVideoDto::try_from(invalid).is_err());
        let part = bilibili::VideoPart {
            video_id: "BV0000000001_p2".into(),
            part: bilibili::Part {
                part: 2,
                title: "分集".into(),
                url: "https://www.bilibili.com/video/BV0000000001?p=2".into(),
                duration_ms: None,
            },
            transcript: None,
            collected_ms: None,
        };
        let json = serde_json::to_value(BilibiliPartDto::try_from(part.clone()).unwrap()).unwrap();
        assert_eq!(
            json,
            json!({"videoId":"BV0000000001_p2","part":2,"partTitle":"分集","sourceUrl":"https://www.bilibili.com/video/BV0000000001?p=2","durationMs":null,"collectedMs":null,"collected":false,"transcript":null,"language":null,"segments":[]})
        );
        assert!(BilibiliPartDto::try_from(bilibili::VideoPart {
            collected_ms: Some(MAX + 1),
            ..part
        })
        .is_err());
        let segment = bilibili::TranscriptSegment {
            start_ms: Some(MAX),
            end_ms: None,
            text: "原文".into(),
            append: true,
            offsets: vec![bilibili::TranscriptWordOffset {
                offset_ms: MAX,
                text: "原".into(),
            }],
        };
        assert_eq!(
            serde_json::to_value(BilibiliTranscriptSegmentDto::try_from(segment.clone()).unwrap())
                .unwrap()["offsets"][0]["offsetMs"],
            MAX
        );
        assert!(
            BilibiliTranscriptSegmentDto::try_from(bilibili::TranscriptSegment {
                start_ms: Some(MAX + 1),
                ..segment.clone()
            })
            .is_err()
        );
        assert!(
            BilibiliTranscriptSegmentDto::try_from(bilibili::TranscriptSegment {
                offsets: vec![bilibili::TranscriptWordOffset {
                    offset_ms: MAX + 1,
                    text: "原".into()
                }],
                ..segment
            })
            .is_err()
        );
        let profile = BilibiliProfileDto::from(bilibili::ChannelProfile {
            channel_id: "123".into(),
            name: "真实昵称".into(),
            avatar_data_url: Some("must-not-leak".into()),
        });
        assert_eq!(
            serde_json::to_value(profile).unwrap(),
            json!({"channelId":"123","name":"真实昵称","url":"https://space.bilibili.com/123"})
        );
    }
    #[test]
    fn ipc_bilibili_query_defaults_and_ai_part_projection_do_not_expose_internal_fields() {
        let query = bilibili::ListQuery::try_from(
            serde_json::from_value::<BilibiliVideoQuery>(json!({})).unwrap(),
        )
        .unwrap();
        assert_eq!(query, bilibili::ListQuery::default());
        assert!(bilibili::ListQuery::try_from(
            serde_json::from_value::<BilibiliVideoQuery>(json!({"limit":0})).unwrap()
        )
        .is_err());
        assert!(serde_json::from_value::<BilibiliVideoQuery>(json!({"fromMs":1})).is_err());
        let item = bilibili::CollectedPart {
            summary: summary(),
            video_id: "BV0000000001_p2".into(),
            part: bilibili::Part {
                part: 2,
                title: "分集".into(),
                url: "https://www.bilibili.com/video/BV0000000001?p=2".into(),
                duration_ms: None,
            },
            collected_ms: MAX,
        };
        let wire = serde_json::to_value(BilibiliCollectedPartDto::try_from(item.clone()).unwrap())
            .unwrap();
        assert_eq!(wire["views"], i64::MAX.to_string());
        assert_eq!(wire["collectedMs"], MAX);
        assert_eq!(wire["videoId"], "BV0000000001_p2");
        for key in [
            "hasCover",
            "favorite",
            "collectedParts",
            "channelSpans",
            "transcript",
            "archiveRoot",
            "cover",
        ] {
            assert!(wire.get(key).is_none());
        }
        assert!(BilibiliCollectedPartDto::try_from(bilibili::CollectedPart {
            collected_ms: MAX + 1,
            ..item
        })
        .is_err());
    }
    #[test]
    fn ipc_export_bilibili_tasks_keep_placeholders_cookies_and_live_phase_separate() {
        let details = bilibili::TaskDetails {
            task: bilibili::Task {
                id: 1,
                kind: bilibili::TaskKind::Channels,
                trigger: bilibili::TaskTrigger::Scheduled,
                source_task_id: None,
                planned_ms: Some(MAX),
                started_ms: MAX,
                ended_ms: None,
                status: bilibili::TaskStatus::Running,
                added: 2,
                placeholders_added: 3,
                error: None,
                unresolved: 1,
                resolved: false,
            },
            attempts: vec![bilibili::Attempt {
                sequence: 1,
                restrictions: vec![bilibili::RestrictionEvent {
                    at_ms: MAX,
                    reason: bilibili::Restriction::Http412,
                    paused: false,
                }],
                target: bilibili::AttemptTarget {
                    stage: bilibili::AttemptStage::Channel,
                    account_id: Some(1),
                    channel_id: Some("123".into()),
                    video_id: None,
                    name: "合成UP主".into(),
                    window: Some(bilibili::Window {
                        from_date: "2026-05-01".parse().unwrap(),
                        to_date: "2026-05-02".parse().unwrap(),
                    }),
                    automatic_retry: true,
                },
                result: bilibili::AttemptResult {
                    status: bilibili::AttemptStatus::Partial,
                    added: 2,
                    placeholders_added: 3,
                    complete_scan: false,
                    failures: vec![bilibili::VideoFailure {
                        video_id: "BV0000000001".into(),
                        reason: "请检查 B 站 Cookies".into(),
                    }],
                    reason: Some("请配置 B 站 Cookies".into()),
                },
                resolved: false,
            }],
        };
        for phase in [
            bilibili::RunPhase::Running,
            bilibili::RunPhase::Cooldown,
            bilibili::RunPhase::Paused,
            bilibili::RunPhase::Stopping,
        ] {
            let run = bilibili::RunState {
                cooldown_until_ms: Some(1_800_000_000_000),
                phase,
                restricted: phase == bilibili::RunPhase::Paused,
                restriction: Some(bilibili::Restriction::Http412),
                videos: Some(bilibili::VideoProgress::Process { done: 2, total: 5 }),
            };
            let wire = serde_json::to_value(
                BilibiliTaskDetailsDto::try_from((details.clone(), Some(run))).unwrap(),
            )
            .unwrap();
            assert_eq!(wire["task"]["status"], "running");
            assert_eq!(wire["task"]["placeholdersAdded"], 3);
            assert_eq!(wire["run"], serde_json::to_value(run).unwrap());
            assert_eq!(wire["run"]["cooldownUntilMs"], 1_800_000_000_000i64);
            assert!(BilibiliRunStateDto::try_from(bilibili::RunState {
                cooldown_until_ms: Some(MAX + 1),
                ..run
            })
            .is_err());
            assert_eq!(wire["attempts"][0]["result"]["placeholdersAdded"], 3);
            assert_eq!(
                wire["attempts"][0]["result"]["reason"],
                "请配置 B 站 Cookies"
            );
            assert_eq!(
                wire["attempts"][0]["target"]["window"],
                json!({"fromDate":"2026-05-01","toDate":"2026-05-02"})
            );
        }
        let wire = serde_json::to_value(
            BilibiliTaskDetailsDto::try_from((details.clone(), None)).unwrap(),
        )
        .unwrap();
        assert_eq!(wire.get("run"), Some(&Value::Null));
        let mut invalid = details;
        invalid.attempts[0].restrictions[0].at_ms = MAX + 1;
        assert!(BilibiliTaskDetailsDto::try_from((invalid, None)).is_err());
    }
}
