use super::{date, execute, now_ms, tasks, Bilibili};
use crate::{
    models::{
        bilibili::{
            Channel, CollectedPart, ListQuery, MetricHistory, PartDetail, VideoDetail, VideoSummary,
        },
        ImportResult,
    },
    platforms::{bilibili as platform, browser},
    services::account,
};
use std::path::Path;

pub fn list(data: &Path, query: &ListQuery) -> ImportResult<Vec<CollectedPart>> {
    validate_query(query)?;
    Bilibili::open(data)?.list(query)
}

pub fn list_cards(data: &Path, query: &ListQuery) -> ImportResult<Vec<VideoSummary>> {
    validate_query(query)?;
    Bilibili::open(data)?.list_cards(query)
}

fn validate_query(query: &ListQuery) -> ImportResult<()> {
    let from = query.from_date.as_deref().map(date::parse).transpose()?;
    let to = query.to_date.as_deref().map(date::parse).transpose()?;
    if from.zip(to).is_some_and(|(from, to)| from > to) {
        return Err("发布日期范围无效".into());
    }
    if query
        .channel_id
        .as_deref()
        .is_some_and(|id| !platform::valid_channel_id(id))
    {
        return Err("B 站 频道编号无效".into());
    }
    Ok(())
}

pub fn channels(data: &Path) -> ImportResult<Vec<Channel>> {
    Bilibili::open(data)?.channels()
}

pub fn followed_channel_id(data: &Path, account_id: i64) -> ImportResult<Option<String>> {
    account::bilibili_channel_id(data, account_id)
}

pub fn detail(data: &Path, id: &str) -> ImportResult<PartDetail> {
    Bilibili::open(data)?
        .detail(id)?
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "未找到已归档视频").into())
}

pub fn cover(data: &Path, id: &str) -> ImportResult<Option<Vec<u8>>> {
    let bytes = Bilibili::open(data)?.cover(id)?;
    if bytes
        .as_deref()
        .is_some_and(|image| !platform::valid_cover(image))
    {
        return Err("B 站 封面格式无效".into());
    }
    Ok(bytes)
}

// open_bilibili_channel({ id }): only an archived video ID, never a caller-supplied URL.
// Each click opens the validated channel in the system browser; no writes or retries.
pub fn open_channel(channel_id: &str) -> ImportResult<()> {
    browser::open(&platform::channel_url(channel_id)?)?;
    Ok(())
}

pub fn open_source(data: &Path, id: &str, part: Option<u32>) -> ImportResult<()> {
    let saved = video_detail(data, id)?.summary.video;
    let canonical = platform::video_url(&saved.bvid)?;
    let url = match part {
        Some(p) if saved.part_count > 1 && p <= saved.part_count && p > 0 => {
            platform::part_url(&saved.bvid, p)?
        }
        Some(p) if p != 1 => return Err("B 站分集序号越界".into()),
        _ => canonical.clone(),
    };
    if canonical != saved.url {
        return Err("原视频链接与已归档视频不一致".into());
    }
    browser::open(&url)?;
    Ok(())
}

pub fn set_favorite(data: &Path, id: &str, enabled: bool) -> ImportResult<()> {
    Bilibili::open(data)?.set_favorite(id, enabled)
}

pub fn favorite_count(data: &Path) -> ImportResult<u32> {
    Bilibili::open(data)?.favorite_count()
}

pub fn metric_history(data: &Path, id: &str) -> ImportResult<MetricHistory> {
    Bilibili::open(data)?.metric_history(id)
}

pub async fn sync_metrics(
    data: &Path,
    id: &str,
    changed: impl Fn(),
) -> ImportResult<MetricHistory> {
    let _lease =
        crate::repositories::bilibili::metrics_lease(data)?.ok_or("正在同步 B 站 互动数据")?;
    Bilibili::open(data)?.recover(true)?;
    let video = video_detail(data, id)?.summary.video;
    let (plan, cookies) = super::collection_plan(data)?;
    let _ = plan;
    let policy = platform::YtdPolicy {
        cookies,
        ..Default::default()
    };
    let task = tasks::begin_metrics(data, &video, now_ms())?;
    changed();
    let result = async {
        let info = platform::info_with_policy(&video.bvid, &policy).await?;
        execute::save_observation(data, &video, &info, None)
    }
    .await;
    tasks::finish_metrics(data, task, &result)?;
    result?;
    metric_history(data, id)
}

pub fn video_detail(data: &Path, bvid: &str) -> ImportResult<VideoDetail> {
    Bilibili::open(data)?
        .video_detail(bvid)?
        .ok_or_else(|| "未找到 B 站稿件".into())
}
