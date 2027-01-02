//! Read only the selected account's Articles tab. Scroll exhaustion is not EOF.
mod pagination;
use crate::models::{browser::Settings, ImportResult};
use pagination::Pagination;
use serde::Deserialize;
use social_common::browser::cdp::Tab;
use std::{path::Path, time::Duration};
use tokio::time::{sleep, timeout};

const WAIT_POLLS: usize = 40;
const STALLED: &str =
    "专栏翻页中途停住，未能读完这个时间段的全部文章。已入库的文章保留，建议稍后重试";
// X sorts by sortIndex, not strictly by publication time.
const BEFORE_WINDOW_RUN: usize = 5;

#[derive(Deserialize)]
struct Page {
    #[serde(default)]
    no_article_tab: bool,
    empty: bool,
    loading: bool,
}

pub struct Candidate {
    pub id: String,
    pub published: i64,
}

#[derive(Default)]
pub struct Scan {
    pub no_article_tab: bool,
    pub candidates: Vec<Candidate>,
    pub oldest: Option<i64>,
    pub incomplete: Option<String>,
}

fn finish(timeline: &mut Pagination<'_>, page: &Page, pending: bool, idle: usize) -> bool {
    if timeline.done() || (page.empty && !page.loading && timeline.is_empty() && !pending) {
        return true;
    }
    if idle >= WAIT_POLLS {
        timeline.scan.incomplete = Some(STALLED.into());
        return true;
    }
    false
}

async fn read(
    tab: &mut Tab,
    handle: &str,
    from: i64,
    to: i64,
    mut progress: impl FnMut(usize) -> bool,
    on_failure: &mut impl FnMut(&[u8], &str),
) -> ImportResult<Scan> {
    tab.watch_responses(pagination::matches);
    tab.navigate(&format!("https://x.com/{handle}/articles"))
        .await?;
    let script = format!(
        "({})({})",
        include_str!("column.js"),
        serde_json::to_string(handle)?
    );
    let mut timeline = Pagination::new(handle, from, to);
    let mut idle = 0;
    // 750 ms per poll: allow 30 s for the tab and 30 s without progress.
    for step in 0..200 {
        sleep(Duration::from_millis(750)).await;
        if !progress(timeline.scan.candidates.len()) {
            return Err("已停止检查专栏，已入库的文章保留".into());
        }
        let value = tab.evaluate(script.clone()).await?;
        super::check_page(&value)?;
        if value["waiting"] == true {
            if step + 1 >= WAIT_POLLS {
                return Err(
                    "未能打开作者的「文章」专栏页，可能页面加载较慢或未登录，请检查登录状态后重试"
                        .into(),
                );
            }
            continue;
        }
        let page: Page = serde_json::from_value(value)
            .map_err(|_| "专栏页面格式发生变化，无法读取文章列表，请稍后重试")?;
        let responses = tab.responses().await;
        idle = if responses.is_empty() { idle + 1 } else { 0 };
        let first_issue = timeline.scan.incomplete.is_none();
        // Drain the whole batch, including any already received after EOF.
        for (url, body) in responses {
            timeline.record(&url, body.as_deref());
        }
        if first_issue && timeline.scan.incomplete.is_some() {
            snapshot(tab, on_failure, "专栏返回异常数据时").await;
        }
        if page.no_article_tab && !timeline.is_empty() {
            return Err("专栏读取中途跳转到作者主页，未能确认全部文章，请稍后重试".into());
        }
        if finish(&mut timeline, &page, tab.responses_pending(), idle) {
            timeline.scan.no_article_tab =
                page.no_article_tab && timeline.scan.incomplete.is_none();
            if timeline.scan.incomplete.as_deref() == Some(STALLED) {
                snapshot(tab, on_failure, "专栏停止加载时的页面").await;
            }
            return Ok(timeline.scan);
        }
        if !page.no_article_tab && !page.loading && step < 199 {
            tab.evaluate("window.scrollBy(0, Math.floor(innerHeight * 0.70))".into())
                .await?;
        }
    }
    snapshot(tab, on_failure, "专栏达到单次翻页上限时的页面").await;
    timeline.scan.incomplete = Some("专栏文章较多，已达到单次翻页上限，未能读完这个时间段的全部文章。已入库的文章保留，请稍后重试".into());
    Ok(timeline.scan)
}

async fn snapshot(tab: &mut Tab, save: &mut impl FnMut(&[u8], &str), label: &str) {
    if let Some(image) = tab.screenshot().await {
        save(&image, label);
    }
}

pub async fn discover(
    settings: Settings,
    port: Option<&Path>,
    handle: &str,
    from: i64,
    to: i64,
    progress: impl Fn(usize) -> bool,
    mut on_failure: impl FnMut(&[u8], &str),
) -> ImportResult<Scan> {
    let mut tab = Tab::open(settings, port)
        .await
        .map_err(|e| super::Interruption::Pause(e.to_string()))?;
    let mut stopped = false;
    let result = timeout(
        Duration::from_secs(210),
        read(
            &mut tab,
            handle,
            from,
            to,
            |found| {
                stopped = !progress(found);
                !stopped
            },
            &mut on_failure,
        ),
    )
    .await;
    if !stopped {
        match &result {
            Err(_) => snapshot(&mut tab, &mut on_failure, "读取作者专栏超时时的页面").await,
            Ok(Err(_)) => snapshot(&mut tab, &mut on_failure, "读取作者专栏出错时的页面").await,
            Ok(Ok(_)) => (),
        }
    }
    let closed = tab.close().await;
    let scan = result.map_err(|_| "读取作者专栏超时，已入库的文章保留，请稍后重试")??;
    closed?;
    Ok(scan)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_requires_confirmation_and_no_response_stalls() {
        let mut timeline = Pagination::new("alice", 0, 10);
        let mut page = Page {
            no_article_tab: false,
            empty: true,
            loading: true,
        };
        assert!(!finish(&mut timeline, &page, false, 1));
        page.loading = false;
        assert!(!finish(&mut timeline, &page, true, 1));
        assert!(finish(&mut timeline, &page, false, 1));
        assert!(timeline.scan.incomplete.is_none());
        page.empty = false;
        assert!(!finish(&mut timeline, &page, false, WAIT_POLLS - 1));
        assert!(finish(&mut timeline, &page, false, WAIT_POLLS));
        assert_eq!(timeline.scan.incomplete.as_deref(), Some(STALLED));
    }
}
