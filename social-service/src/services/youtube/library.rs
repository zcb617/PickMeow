use super::{date, execute, now_ms, tasks, Youtube};
use crate::{
    models::{
        youtube::{Channel, ListQuery, MetricHistory, VideoDetail, VideoSummary},
        ImportResult,
    },
    platforms::{browser, youtube as platform},
    services::account,
};
use std::path::Path;

pub fn list(data: &Path, query: &ListQuery) -> ImportResult<Vec<VideoSummary>> {
    validate_query(query)?;
    Youtube::open(data)?.list(query)
}

pub fn list_cards(data: &Path, query: &ListQuery) -> ImportResult<Vec<VideoSummary>> {
    validate_query(query)?;
    Youtube::open(data)?.list_cards(query)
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
        return Err("YouTube 频道编号无效".into());
    }
    Ok(())
}

pub fn channels(data: &Path) -> ImportResult<Vec<Channel>> {
    Youtube::open(data)?.channels()
}

pub fn followed_channel_id(data: &Path, account_id: i64) -> ImportResult<Option<String>> {
    Ok(account::youtube_archive_id(data, account_id)?.filter(|id| platform::valid_channel_id(id)))
}

pub fn detail(data: &Path, id: &str) -> ImportResult<VideoDetail> {
    Youtube::open(data)?
        .detail(id)?
        .ok_or_else(|| "未找到已归档视频".into())
}

pub fn cover(data: &Path, id: &str) -> ImportResult<Option<Vec<u8>>> {
    let bytes = Youtube::open(data)?.cover(id)?;
    if bytes
        .as_deref()
        .is_some_and(|image| !platform::valid_cover(image))
    {
        return Err("YouTube 封面格式无效".into());
    }
    Ok(bytes)
}

// open_youtube_channel({ id }): only an archived video ID, never a caller-supplied URL.
// Each click opens the validated channel in the system browser; no writes or retries.
pub fn open_channel(data: &Path, id: &str) -> ImportResult<()> {
    let video = detail(data, id)?.summary.video;
    browser::open(&platform::channel_url(&video.channel_id)?)?;
    Ok(())
}

pub fn open_source(data: &Path, id: &str) -> ImportResult<()> {
    let saved = detail(data, id)?.summary.video;
    let url = platform::video_url(&saved.id)?;
    if url != saved.url {
        return Err("原视频链接与已归档视频不一致".into());
    }
    browser::open(&url)?;
    Ok(())
}

pub fn set_favorite(data: &Path, id: &str, enabled: bool) -> ImportResult<()> {
    Youtube::open(data)?.set_favorite(id, enabled)
}

pub fn favorite_count(data: &Path) -> ImportResult<u32> {
    Youtube::open(data)?.favorite_count()
}

pub fn metric_history(data: &Path, id: &str) -> ImportResult<MetricHistory> {
    Youtube::open(data)?.metric_history(id)
}

pub async fn sync_metrics(
    data: &Path,
    id: &str,
    changed: impl Fn(),
) -> ImportResult<MetricHistory> {
    let _lease =
        crate::repositories::youtube::metrics_lease(data)?.ok_or("正在同步 YouTube 互动数据")?;
    Youtube::open(data)?.recover(true)?;
    let video = detail(data, id)?.summary.video;
    let (plan, cookies) = super::collection_plan(data)?;
    let po_token = platform::PoTokenSession::acquire(plan.po_token, cookies).await?;
    let task = tasks::begin_metrics(data, &video, now_ms())?;
    changed();
    let result = async {
        let info = platform::info_with_policy(&video.id, po_token.policy()).await?;
        execute::save_observation(data, &video, &info, None)
    }
    .await;
    drop(po_token);
    tasks::finish_metrics(data, task, &result)?;
    result?;
    metric_history(data, id)
}
