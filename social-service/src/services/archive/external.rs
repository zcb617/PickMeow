use crate::{
    models::api::{self, QueryError, QueryResult},
    repositories::archive::{Library, VideoFile},
};
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone};
use std::{
    collections::HashSet,
    io,
    path::Path,
    sync::{atomic::AtomicBool, Arc, Mutex},
};

const VIDEO_CHUNK_BYTES: u64 = 64 * 1024;
const DEFAULT_FRAME_COUNT: usize = 4;
const MAX_FRAME_COUNT: usize = 8;

pub struct ExternalVideoStream {
    file: Arc<Mutex<VideoFile>>,
    len: u64,
    mime: &'static str,
}

impl ExternalVideoStream {
    pub fn byte_len(&self) -> u64 {
        self.len
    }

    pub fn mime(&self) -> &'static str {
        self.mime
    }

    pub async fn read_chunk(&self, offset: u64, remaining: u64) -> io::Result<Vec<u8>> {
        let count = remaining
            .min(self.len.saturating_sub(offset))
            .min(VIDEO_CHUNK_BYTES) as usize;
        let file = self.file.clone();
        tokio::task::spawn_blocking(move || {
            let mut file = file.lock().unwrap();
            let mut chunk = vec![0; count];
            file.read_exact_at(offset, &mut chunk)?;
            Ok(chunk)
        })
        .await
        .map_err(|_| io::Error::other("读取视频失败"))?
    }
}

pub fn authors(data: &Path, q: api::AuthorQuery) -> QueryResult<Vec<api::AuthorSummary>> {
    Ok(Library::open(data)?.authors(&q)?)
}
fn boundary(raw: &str, end: bool) -> QueryResult<i64> {
    let s = raw.trim();
    if let Ok(ms) = s.parse() {
        return Ok(ms);
    }
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Ok(t.timestamp_millis());
    }
    let invalid = QueryError::Invalid("时间应为日期、ISO 8601 时间或毫秒时间戳");
    let local = if let Ok(day) = s.parse::<NaiveDate>() {
        if end {
            day.and_hms_milli_opt(23, 59, 59, 999)
        } else {
            day.and_hms_opt(0, 0, 0)
        }
    } else {
        s.parse::<NaiveDateTime>().ok()
    };
    local
        .and_then(|t| Local.from_local_datetime(&t).single())
        .map(|t| t.timestamp_millis())
        .ok_or(invalid)
}
pub fn query_articles(data: &Path, q: api::ArticleQuery) -> QueryResult<api::ArticlePage> {
    q.validate()?;
    let from = q.from.as_deref().map(|s| boundary(s, false)).transpose()?;
    let to = q.to.as_deref().map(|s| boundary(s, true)).transpose()?;
    if matches!((from,to),(Some(start),Some(end)) if start>end) {
        return Err(QueryError::Invalid("起始时间不能晚于结束时间"));
    }
    Ok(Library::open(data)?.query_articles(&q, from, to)?)
}
fn render(lib: &mut Library, id: &str) -> QueryResult<api::ArticleContent> {
    let (a, collected_ms, body, cover, mut blocks, video_candidates) =
        lib.current_content(id)?.ok_or(QueryError::NotFound)?;
    for (index, format, header) in video_candidates {
        if infer::get(&header).map(|kind| kind.mime_type()) == Some(format.mime_type()) {
            if let Some(block) = blocks.get_mut(index) {
                block.available = Some(true);
            }
        }
    }
    if blocks.is_empty() {
        let text = if body.trim().is_empty() && a.state == "excerpt" {
            a.excerpt.clone().unwrap_or_default()
        } else {
            body
        };
        if !text.trim().is_empty() {
            blocks.push(api::PublicBlock {
                position: 0,
                kind: "text".into(),
                text: Some(text),
                available: None,
            })
        }
    }
    let mut images = vec![];
    if let Some(available) = cover {
        images.push(api::ArticleImageRef {
            kind: api::ArticleImageKind::Cover,
            position: None,
            available,
        });
    }
    let mut videos = vec![];
    for block in &blocks {
        match block.kind.as_str() {
            "image" => images.push(api::ArticleImageRef {
                kind: api::ArticleImageKind::Block,
                position: Some(block.position),
                available: block.available.unwrap_or(false),
            }),
            "video" => videos.push(api::ArticleVideoRef {
                position: block.position,
                available: block.available.unwrap_or(false),
            }),
            _ => {}
        }
    }
    let mut markdown = format!(
        "# {}\n\n- 作者：{} ({})\n- 发布时间：{}\n- 原文链接：{}\n- 状态：{}",
        a.title,
        a.author,
        a.handle,
        a.published.as_deref().unwrap_or("未知"),
        a.source_url,
        a.state
    );
    if let Some(available) = cover {
        markdown.push_str(if available {
            "\n- 封面图：可用（cover）"
        } else {
            "\n- 封面图：未归档"
        });
    }
    markdown.push_str("\n\n---");
    for block in &blocks {
        let placeholder;
        let text = match block.kind.as_str() {
            "image" => {
                placeholder = if block.available == Some(true) {
                    format!("[图片 position={}]", block.position)
                } else {
                    format!("[图片 position={}（未归档）]", block.position)
                };
                placeholder.as_str()
            }
            "video" => {
                placeholder = if block.available == Some(true) {
                    format!("[视频 position={}]", block.position)
                } else {
                    format!("[视频 position={}（未归档）]", block.position)
                };
                placeholder.as_str()
            }
            _ => block.text.as_deref().unwrap_or_default(),
        };
        let mut blank = true;
        for line in text.trim_matches(['\r', '\n']).lines() {
            if line.trim().is_empty() {
                blank = true;
                continue;
            }
            markdown.push_str(if blank { "\n\n" } else { "\n" });
            markdown.push_str(line);
            blank = false;
        }
    }
    Ok(api::ArticleContent {
        summary: a,
        collected_ms,
        images,
        videos,
        blocks,
        markdown,
    })
}
pub fn article_content(data: &Path, id: &str) -> QueryResult<api::ArticleContent> {
    render(&mut Library::open(data)?, id)
}
pub fn article_cover(data: &Path, id: &str) -> QueryResult<api::ArticleImage> {
    Library::open(data)?.external_cover(id)
}
pub fn article_image(data: &Path, id: &str, position: i64) -> QueryResult<api::ArticleImage> {
    if position < 0 {
        return Err(QueryError::Invalid("图片位置无效"));
    }
    Library::open(data)?.external_image(id, position)
}
fn open_validated_external_video(data: &Path, id: &str, position: i64) -> QueryResult<VideoFile> {
    if position < 0 {
        return Err(QueryError::Invalid("视频位置无效"));
    }
    let video = Library::open(data)?.external_video(id, position)?;
    if infer::get(video.header()).map(|kind| kind.mime_type()) != Some(video.expected_mime()) {
        return Err(QueryError::MediaNotFound("视频不存在或未归档"));
    }
    Ok(video)
}
pub fn open_external_video(
    data: &Path,
    id: &str,
    position: i64,
) -> QueryResult<ExternalVideoStream> {
    let video = open_validated_external_video(data, id, position)?;
    let len = video.byte_len();
    let mime = video.expected_mime();
    Ok(ExternalVideoStream {
        file: Arc::new(Mutex::new(video)),
        len,
        mime,
    })
}
#[cfg(target_os = "linux")]
fn map_video_tool_error(err: crate::platforms::archive_video::VideoToolError) -> QueryError {
    match err {
        crate::platforms::archive_video::VideoToolError::MissingBinary(msg)
        | crate::platforms::archive_video::VideoToolError::Busy(msg)
        | crate::platforms::archive_video::VideoToolError::Cancelled(msg) => {
            QueryError::Unavailable(msg)
        }
        crate::platforms::archive_video::VideoToolError::DecodeFailed(msg) => {
            QueryError::MediaNotFound(msg)
        }
    }
}
fn round_seconds(value: Option<f64>) -> Option<f64> {
    value.map(|d| (d * 100.0).round() / 100.0)
}
pub fn article_video_info(
    data: &Path,
    id: &str,
    position: i64,
    cancel: &AtomicBool,
) -> QueryResult<api::ArticleVideoInfo> {
    let video = open_validated_external_video(data, id, position)?;
    let bytes = video.byte_len();
    let mime_type = video.expected_mime();
    #[cfg(target_os = "linux")]
    {
        let (file, format, len) = video.into_input();
        let probe = crate::platforms::archive_video::probe(file, format, len, cancel)
            .map_err(map_video_tool_error)?;
        Ok(api::ArticleVideoInfo {
            article_id: id.to_owned(),
            position,
            mime_type,
            bytes,
            duration_seconds: round_seconds(probe.duration_seconds),
            width: probe.width,
            height: probe.height,
            has_audio: probe.has_audio,
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        drop((video, bytes, mime_type, cancel));
        Err(QueryError::Unavailable("当前系统不支持读取视频元信息"))
    }
}
fn plan_video_timestamps(
    duration_seconds: Option<f64>,
    count: Option<usize>,
    timestamps: Option<&[f64]>,
) -> QueryResult<Vec<f64>> {
    if count.is_some() && timestamps.is_some() {
        return Err(QueryError::Invalid("count 与 timestamps 不可同时传入"));
    }
    if let Some(ts) = timestamps {
        if !(1..=MAX_FRAME_COUNT).contains(&ts.len()) {
            return Err(QueryError::Invalid("timestamps 须提供 1 至 8 个时间点"));
        }
        let mut plan = Vec::with_capacity(ts.len());
        for &t in ts {
            if !t.is_finite() || t < 0.0 {
                return Err(QueryError::Invalid("时间点必须为非负有效数字"));
            }
            if let Some(duration) = duration_seconds {
                if t > duration {
                    return Err(QueryError::Invalid("指定时间点超出视频时长"));
                }
            }
            plan.push((t * 100.0).round() / 100.0);
        }
        return Ok(plan);
    }
    let count = count.unwrap_or(DEFAULT_FRAME_COUNT);
    if !(1..=MAX_FRAME_COUNT).contains(&count) {
        return Err(QueryError::Invalid("count 应为 1 至 8"));
    }
    let Some(duration) = duration_seconds.filter(|&d| d > 0.2) else {
        return Ok(vec![0.0]);
    };
    if count == 1 {
        return Ok(vec![0.0]);
    }
    let span = duration * 0.85;
    Ok((0..count)
        .map(|i| {
            let t = (i as f64) * span / ((count - 1) as f64);
            (t * 100.0).round() / 100.0
        })
        .collect())
}
pub fn article_video_frames(
    data: &Path,
    id: &str,
    position: i64,
    count: Option<usize>,
    timestamps: Option<Vec<f64>>,
    cancel: &AtomicBool,
) -> QueryResult<api::ArticleVideoFrames> {
    // Reject obvious argument errors before touching disk or FFmpeg.
    let _ = plan_video_timestamps(None, count, timestamps.as_deref())?;
    let video = open_validated_external_video(data, id, position)?;
    #[cfg(target_os = "linux")]
    {
        let (file, format, len) = video.into_input();
        let extracted = crate::platforms::archive_video::probe_and_extract_frames(
            file,
            format,
            len,
            cancel,
            |probe| plan_video_timestamps(probe.duration_seconds, count, timestamps.as_deref()),
            map_video_tool_error,
        )?;
        let frames = extracted
            .frames
            .into_iter()
            .map(|(timestamp_seconds, bytes)| api::ArticleVideoFrame {
                timestamp_seconds,
                mime_type: "image/jpeg",
                bytes,
            })
            .collect();
        Ok(api::ArticleVideoFrames {
            article_id: id.to_owned(),
            position,
            duration_seconds: round_seconds(extracted.probe.duration_seconds),
            frames,
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        drop((video, count, timestamps, cancel));
        Err(QueryError::Unavailable("当前系统不支持提取视频帧"))
    }
}
pub fn articles_batch(
    data: &Path,
    ids: Option<Vec<String>>,
    filter: Option<api::ArticleQuery>,
    limit: Option<u32>,
) -> QueryResult<api::ArticlesBatchResult> {
    let ids = match (ids, filter) {
        (Some(ids), None) if limit.is_none() && (1..=20).contains(&ids.len()) => ids,
        (None, Some(mut q))
            if q.offset.is_none()
                && q.limit.is_none()
                && (1..=20).contains(&limit.unwrap_or(10)) =>
        {
            q.limit = Some(limit.unwrap_or(10));
            query_articles(data, q)?
                .items
                .into_iter()
                .map(|a| a.id)
                .collect()
        }
        _ => {
            return Err(QueryError::Invalid(
                "请传入 1 至 20 个 ids，或 filter 和可选的 limit（1 至 20），不可同时传入",
            ))
        }
    };
    let mut seen = HashSet::new();
    let mut items = vec![];
    let mut missing_ids = vec![];
    let mut lib = Library::open(data)?;
    for id in ids {
        if !seen.insert(id.clone()) {
            continue;
        }
        match render(&mut lib, &id) {
            Ok(item) => items.push(item),
            Err(QueryError::NotFound) => missing_ids.push(id),
            Err(e) => return Err(e),
        }
    }
    Ok(api::ArticlesBatchResult { items, missing_ids })
}
pub fn latest_metrics_batch(
    data: &Path,
    ids: &[String],
) -> QueryResult<Vec<api::ArticleMetricsEntry>> {
    if !(1..=100).contains(&ids.len()) {
        return Err(QueryError::Invalid("互动查询须提供 1 至 100 个 ID"));
    }
    Ok(Library::open(data)?.latest_metrics(ids)?)
}
pub fn latest_metrics(data: &Path, id: &str) -> QueryResult<Option<api::ArticleLatestMetrics>> {
    let row = latest_metrics_batch(data, &[id.into()])?
        .pop()
        .ok_or(QueryError::Internal)?;
    if row.found {
        Ok(row.metrics)
    } else {
        Err(QueryError::NotFound)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_date_bounds() {
        let start = boundary("2026-01-10", false).unwrap();
        let end = boundary("2026-01-10", true).unwrap();
        assert_eq!(end - start, 86399999);
        assert_eq!(boundary("1970-01-01T08:00:00+08:00", false), Ok(0));
        assert!(boundary("invalid", false).is_err())
    }
}
