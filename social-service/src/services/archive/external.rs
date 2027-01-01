use crate::{
    models::api::{self, QueryError, QueryResult},
    repositories::archive::{Library, VideoFile},
};
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone};
use std::{
    io,
    path::Path,
    sync::{Arc, Mutex},
};

const VIDEO_CHUNK_BYTES: u64 = 64 * 1024;
const DEFAULT_FRAME_COUNT: usize = 4;
const MAX_FRAME_COUNT: usize = 8;

pub struct ExternalVideoStream {
    pub(super) file: Arc<Mutex<VideoFile>>,
    pub(super) len: u64,
    pub(super) mime: &'static str,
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

pub(super) fn boundary(raw: &str, end: bool) -> QueryResult<i64> {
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

pub(super) fn render(lib: &mut Library, id: &str) -> QueryResult<api::ArticleContent> {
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

pub(super) fn open_validated_external_video(
    data: &Path,
    id: &str,
    position: i64,
) -> QueryResult<VideoFile> {
    if position < 0 {
        return Err(QueryError::Invalid("视频位置无效"));
    }
    let video = Library::open(data)?.external_video(id, position)?;
    if infer::get(video.header()).map(|kind| kind.mime_type()) != Some(video.expected_mime()) {
        return Err(QueryError::MediaNotFound("视频不存在或未归档"));
    }
    Ok(video)
}

#[cfg(target_os = "linux")]
pub(super) fn map_video_tool_error(
    err: crate::platforms::archive_video::VideoToolError,
) -> QueryError {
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
pub(super) fn round_seconds(value: Option<f64>) -> Option<f64> {
    value.map(|d| (d * 100.0).round() / 100.0)
}

pub(super) fn plan_video_timestamps(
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
