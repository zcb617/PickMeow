//! Direct CDP transport for the detail branch of claw_info's x_long and x_capture.
mod metrics;
pub(crate) use metrics::ReviewPage;
mod repair;
mod video;
mod video_slots;
use crate::models::{browser::Settings, capture::Capture, ImportResult};
use base64::{engine::general_purpose::STANDARD, Engine};
pub(crate) use repair::repair;
use serde_json::{json, Value};
use social_common::browser::cdp::Tab;
use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime},
};
use tokio::{
    sync::watch,
    time::{sleep, timeout, timeout_at, Instant},
};
pub(crate) use video::archive_url;
#[cfg(test)]
pub(crate) use video::set_test_executable as set_test_article_video_executable;

#[derive(Debug)]
pub struct Paywall;

impl std::fmt::Display for Paywall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("该长文为付费订阅专属，当前账号未解锁，已跳过")
    }
}
impl std::error::Error for Paywall {}

async fn read(tab: &mut Tab, handle: &str, url: &str) -> ImportResult<Capture> {
    let id = url.rsplit('/').next().unwrap_or_default();
    let watched_id = id.to_owned();
    tab.watch_optional_responses(move |src| video_slots::matches(src, &watched_id));
    tab.navigate(url).await?;
    let mut slots = Vec::<video_slots::Slot>::new();
    let mut empty_content_state: Option<bool> = None;
    let mut previous = None;
    let mut stalled = 0;
    let mut stable = None;
    // 500 ms per poll: allow 40 s for initial content and 15 s for a stalled scroll.
    for step in 0..200 {
        sleep(Duration::from_millis(500)).await;
        // Video metadata is best effort: slow/missing Network.getResponseBody must
        // not disrupt Markdown, images, or existing CDP page verification.
        for (src, body) in tab.responses().await {
            let parsed = body
                .as_ref()
                .filter(|body| body.len() <= 8 * MIB)
                .and_then(|body| serde_json::from_str::<Value>(body).ok());
            if let Some(v) = parsed.as_ref() {
                if let Some(found) = video_slots::slots(v, id) {
                    if found.len() >= slots.len() {
                        slots = found;
                    }
                }
                if video_slots::is_article_detail_response(&src) {
                    match video_slots::content_state_empty(v, id) {
                        Some(false) => empty_content_state = Some(false),
                        Some(true) if empty_content_state != Some(false) => {
                            empty_content_state = Some(true);
                        }
                        _ => {}
                    }
                }
            }
        }
        let allow_empty_body = empty_content_state == Some(true);
        let hints: Vec<_> = slots
            .iter()
            .map(|slot| (&slot.key, slot.urls.len()))
            .collect();
        let script = format!(
            "({})({}, ({}), ({}), ({}))",
            include_str!("read.js"),
            json!({"handle":handle,"detail":url,"videoSlots":hints,"allowEmptyBody":allow_empty_body}),
            include_str!("dom.js"),
            include_str!("layout.js"),
            include_str!("format.js")
        );
        let mut value = tab.evaluate(script).await?;
        super::check_page(&value)?;
        if value["paywall"] == true {
            return Err(Paywall.into());
        }
        if value["waiting"] == true {
            if step + 1 >= 80 {
                return Err(
                    "页面加载超时（40 秒未出现完整长文），可能是网络较慢或帖子结构特殊，本次未入库，建议稍后重试".into(),
                );
            }
            continue;
        }
        if let Some(y) = value["y"].as_i64() {
            stable = None;
            stalled = if previous == Some(y) { stalled + 1 } else { 0 };
            if stalled >= 30 {
                break;
            }
            previous = Some(y);
            continue;
        }
        if let Some(blocks) = value["blocks"].as_array_mut() {
            for block in blocks.iter_mut().filter(|block| block["type"] == "video") {
                let Some(slot) = block["videoSlot"].as_array() else {
                    continue;
                };
                let src = (|| {
                    let key = slot.first()?.as_str()?;
                    let index = usize::try_from(slot.get(1)?.as_u64()?).ok()?;
                    slots.iter().find(|s| s.key == key)?.urls.get(index)
                })();
                block["url"] = json!(src);
            }
        }
        let mut item: Capture = serde_json::from_value(value)
            .map_err(|_| "页面格式发生变化，未读到完整长文，本次未入库，请稍后重试")?;
        let empty_body = item.body.trim().is_empty();
        if item.url != url
            || !item.complete
            || item.title.trim().is_empty()
            || (empty_body && !(allow_empty_body && item.blocks.is_empty()))
            || chrono::DateTime::parse_from_rfc3339(&item.published).is_err()
        {
            return Err("原帖链接、发布时间或正文不完整，本次未入库，请检查原帖后重试".into());
        }
        item.empty_body = empty_body;
        // Wait for a second consistent reading after scrolling/lazy loading.
        let state = (
            item.body.clone(),
            item.cover.clone(),
            item.blocks
                .iter()
                .map(|b| (b.kind.clone(), b.url.clone()))
                .collect::<Vec<_>>(),
        );
        if stable.as_ref() != Some(&state) {
            stable = Some(state);
            continue;
        }
        let ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_millis();
        item.collected = chrono::DateTime::from_timestamp_millis(ms as i64)
            .ok_or("系统时间无效")?
            .to_rfc3339();
        return Ok(item);
    }
    Err("文章较长或页面滚动卡住，未能读到末尾，本次未入库（本地内容不受影响，建议稍后重试）".into())
}

const MIB: usize = 1024 * 1024;
const IMAGE_MAX_BYTES: usize = 32 * MIB;

#[derive(Debug)]
struct ArticleTimeout;

impl std::fmt::Display for ArticleTimeout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("长文媒体任务耗尽整篇时限")
    }
}
impl std::error::Error for ArticleTimeout {}

#[cfg(test)]
thread_local! {
    pub(crate) static TEST_MEDIA_ELAPSED: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::ZERO) };
}

fn article_end(budget: Duration) -> Instant {
    #[cfg(test)]
    let budget = budget.saturating_sub(TEST_MEDIA_ELAPSED.get());
    Instant::now() + budget
}

async fn within_article<T>(
    end: Instant,
    work: impl std::future::Future<Output = ImportResult<T>>,
    timeout_message: impl FnOnce() -> String,
) -> ImportResult<T> {
    let result = timeout_at(end, work).await;
    // Tokio may return a ready inner result even when the timer is also ready.
    match result {
        Ok(result)
            if Instant::now() < end && !matches!(&result, Err(e) if e.is::<ArticleTimeout>()) =>
        {
            result
        }
        _ => Err(timeout_message().into()),
    }
}

struct Media<'a> {
    tab: &'a mut Tab,
    data: &'a Path,
    folder: &'a Path,
    article_end: Instant,
    video_max_bytes: u64,
    blocked: bool,
    video_setup_failed: bool,
    reason: String,
}

impl Media<'_> {
    async fn download(
        &mut self,
        src: &str,
        stem: &str,
        video: bool,
    ) -> ImportResult<Option<(String, String)>> {
        self.reason = if self.blocked {
            "访问受限"
        } else if src.is_empty() {
            "未取得媒体地址"
        } else {
            "媒体地址或文件类型不支持"
        }
        .into();
        if self.blocked || src.is_empty() {
            return Ok(None);
        }
        if video {
            let result = if self.video_setup_failed {
                Err(video::Failure::Unavailable)
            } else {
                video::download(
                    src,
                    self.data,
                    self.folder,
                    stem,
                    self.video_max_bytes,
                    self.article_end,
                )
                .await
            };
            return match result {
                Ok(file) => Ok(Some((file, "视频直链".into()))),
                Err(video::Failure::ArticleTimeout) => Err(ArticleTimeout.into()),
                Err(failure) => {
                    self.blocked = matches!(failure, video::Failure::Blocked);
                    self.video_setup_failed = matches!(failure, video::Failure::Unavailable);
                    self.reason = failure.message().into();
                    Ok(None)
                }
            };
        }
        let mut url = url::Url::parse(src)?;
        let original =
            url.path().starts_with("/media/") && url.query_pairs().any(|(k, _)| k == "name");
        if original {
            let format = url
                .query_pairs()
                .find(|(k, _)| k == "format")
                .map(|(_, v)| v.into_owned());
            url.set_query(None);
            if let Some(fmt) = format {
                url.query_pairs_mut().append_pair("format", &fmt);
            }
            url.query_pairs_mut().append_pair("name", "orig");
        }
        let opts = json!({"url":url.as_str(),"maxBytes":IMAGE_MAX_BYTES});
        let value = self
            .tab
            .evaluate(format!("({})({opts})", include_str!("media.js")))
            .await?;
        if value["blocked"] == true {
            self.blocked = true;
            self.reason = "访问受限".into();
            return Ok(None);
        }
        let Some(encoded) = value["data"].as_str() else {
            if let Some(reason) = value["reason"].as_str() {
                self.reason = reason.to_owned();
            }
            return Ok(None);
        };
        let raw = STANDARD.decode(encoded).map_err(|_| "媒体数据损坏")?;
        if raw.len() > IMAGE_MAX_BYTES {
            return Ok(None);
        }
        let ext = match infer::get(&raw).map(|t| t.mime_type()) {
            Some("image/jpeg") => "jpg",
            Some("image/png") => "png",
            Some("image/gif") => "gif",
            Some("image/webp") => "webp",
            _ => return Ok(None),
        };
        let name = format!("{stem}.{ext}");
        fs::write(self.folder.join(&name), raw)?;
        let method = if original {
            "原图请求"
        } else {
            "页面图片"
        };
        Ok(Some((name, method.into())))
    }
}

async fn extract(
    tab: &mut Tab,
    handle: &str,
    url: &str,
    workspace: &ArticleWorkspace<'_>,
    article_end: Instant,
) -> ImportResult<Capture> {
    let mut item = read(tab, handle, url).await?;
    let mut media = Media {
        tab,
        data: workspace.data,
        folder: workspace.folder,
        article_end,
        video_max_bytes: workspace.video_max_bytes,
        blocked: false,
        video_setup_failed: false,
        reason: String::new(),
    };
    let (mut images, mut videos) = (0, 0);
    for b in &mut item.blocks {
        let name = match b.kind.as_str() {
            "text" => continue,
            "image" => {
                images += 1;
                format!("图片/{images:03}")
            }
            "video" => {
                videos += 1;
                format!("视频/{videos:03}")
            }
            _ => return Err("未识别的文章内容块".into()),
        };
        let video = b.kind == "video";
        let src = b.url.as_deref().unwrap_or_default();
        let result = media.download(src, &name, video).await?;
        if video {
            b.url = video::archive_url(src);
        }
        if let Some((file, method)) = result {
            b.file = Some(file);
            b.method = Some(method);
        } else {
            if video {
                b.missing_reason = Some(media.reason.clone());
            }
            item.missing
                .push(format!("{name} 未保存：{}", media.reason));
        }
    }
    for (source, stem) in [(&mut item.cover, "封面"), (&mut item.avatar, "头像")] {
        if let Some(src) = source.take() {
            *source = media
                .download(&src, stem, false)
                .await?
                .map(|(file, _)| file);
            if source.is_none() {
                item.missing.push(format!("{stem}未保存：{}", media.reason));
            }
        }
    }
    // A restriction is a stop signal, not another missing file.
    item.restricted = media.blocked;
    Ok(item)
}

pub(crate) struct ArticleWorkspace<'a> {
    pub data: &'a Path,
    pub folder: &'a Path,
    pub video_max_bytes: u64,
    pub exiting: watch::Receiver<bool>,
}

const EXITING: &str = "客户端正在退出，本次长文任务未完成";
const EXIT_TAB_CLOSE_TIME: Duration = Duration::from_secs(2);

async fn wait_for_exit(exiting: &mut watch::Receiver<bool>) {
    if exiting.wait_for(|exiting| *exiting).await.is_err() {
        std::future::pending::<()>().await;
    }
}

async fn close_article_tab(tab: Tab, mut exiting: watch::Receiver<bool>) -> ImportResult<()> {
    let close = tab.close();
    tokio::pin!(close);
    tokio::select! {
        biased;
        _ = wait_for_exit(&mut exiting) => {
            // Continue the same close request, even if shutdown started during normal closure.
            let _ = timeout(EXIT_TAB_CLOSE_TIME, &mut close).await;
            Err(EXITING.into())
        }
        result = &mut close => result,
    }
}

pub(crate) async fn capture(
    settings: Settings,
    port_file: Option<&Path>,
    handle: &str,
    url: &str,
    workspace: ArticleWorkspace<'_>,
    timeout_seconds: u32,
    on_failure: Option<impl FnOnce(&[u8], &str)>,
) -> ImportResult<Capture> {
    let mut tab = Tab::open(settings, port_file)
        .await
        .map_err(|e| super::Interruption::Pause(e.to_string()))?;
    let end = article_end(Duration::from_secs(u64::from(timeout_seconds)));
    let mut exiting = workspace.exiting.clone();
    let result: ImportResult<_> = tokio::select! {
        biased;
        _ = wait_for_exit(&mut exiting) => Err(EXITING.into()),
        result = async {
            let result = within_article(
                end,
                extract(&mut tab, handle, url, &workspace, end),
                || format!("同步这篇长文超时（超过 {timeout_seconds} 秒），本次未入库，建议稍后重试"),
            ).await;
            if !matches!(&result, Ok(item) if !item.restricted)
                && !matches!(&result, Err(e) if e.is::<Paywall>())
            {
                if let Some(save) = on_failure {
                    if let Some(image) = tab.screenshot().await {
                        let id = url.rsplit('/').next().unwrap_or_default();
                        let scene = if result.is_ok() { "媒体下载受限时的页面" } else { "采集失败现场" };
                        save(&image, &format!("帖子 {id} {scene}"));
                    }
                }
            }
            result
        } => result,
    };
    let closed = close_article_tab(tab, exiting).await;
    if matches!(&result, Err(e) if e.is::<Paywall>()) {
        closed?;
        return Err(Paywall.into());
    }
    let item = result?;
    closed?;
    Ok(item)
}
