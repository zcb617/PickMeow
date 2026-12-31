mod parse;
mod shutdown;

use super::ShortPostSource;
use crate::{
    models::{
        browser::Settings,
        short_post::{FetchRequest, FetchResult, FetchScope, ShortPost},
        ImportResult,
    },
    platforms::x::profile,
};
use parse::{parse_page, target_post, Page};
use shutdown::{Jobs, EXITING, JOBS};
use social_common::browser::cdp::Tab;
use std::{
    collections::HashSet,
    future::Future,
    path::PathBuf,
    pin::Pin,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tokio::time::{sleep, timeout, timeout_at, Instant};
use url::Url;

const AUTHOR_LIMIT: Duration = Duration::from_secs(210);
const PAGE_LIMIT: Duration = Duration::from_secs(30);
const POLL_INTERVAL: Duration = Duration::from_millis(1200);
const CLOSE_LIMIT: Duration = Duration::from_secs(3);
const PAGE_STATE: &str = r#"(() => {
    const visible = selector => [...document.querySelectorAll(selector)].filter(node => node.getClientRects().length);
    const gate = visible('[data-testid=loginButton],[data-testid=LoginForm_Login_Button],[data-testid=OCF_CallToAction_Button],[data-testid=sheetDialog] input,iframe[src*="captcha" i],iframe[title*="challenge" i]').length > 0;
    const alerts = visible('[role=alert],[data-testid=error-detail],[data-testid=emptyState]').map(node => node.innerText).join(' ');
    return {origin:location.origin, path:location.pathname, visible:document.visibilityState === 'visible',
        blocked: gate || /^\/(login|account\/access|i\/flow)(?:\/|$)/.test(location.pathname) || /rate limit|too many requests|请求过多|次数限制|超过频率|利用制限|verify you are human|验证你是人类|log in to continue|登录后继续/i.test(alerts)};
})()"#;

fn author_delay() -> Duration {
    Duration::from_millis(2000 + getrandom::u64().unwrap_or_default() % 3001)
}

pub(crate) struct XBrowserSource {
    // Each batch owns one source and visits authors sequentially.
    previous_window: AtomicBool,
    settings: Settings,
    port_file: Option<PathBuf>,
}

impl XBrowserSource {
    pub(crate) fn new(settings: Settings, port_file: Option<PathBuf>) -> Self {
        Self {
            settings,
            port_file,
            previous_window: AtomicBool::new(false),
        }
    }

    async fn fetch_author(
        &self,
        request: FetchRequest,
        jobs: &Jobs,
        page_limit: Duration,
        image: &mut Option<Vec<u8>>,
    ) -> ImportResult<FetchResult> {
        let mut scan = Scan::default();
        if request.scope == FetchScope::Count(0) {
            return scan.finish(None);
        }
        let url = profile(&request.handle)?;
        let job = jobs.begin()?;
        let mut exiting = job.exiting();
        if self.previous_window.swap(false, Ordering::Relaxed) {
            tokio::select! {
                _ = exiting.wait_for(|value| *value) => return Err(EXITING.into()),
                _ = sleep(author_delay()) => {},
            }
        }
        let author_deadline = Instant::now() + AUTHOR_LIMIT;
        let mut tab = tokio::select! {
            biased;
            _ = exiting.wait_for(|value| *value) => return Err(EXITING.into()),
            tab = timeout_at(author_deadline, Tab::open_window(self.settings.clone(), self.port_file.as_deref())) => {
                tab.map_err(|_| "XBrowser 连接浏览器超时")?
                    .map_err(|error| format!("XBrowser 无法打开独立窗口：{error}"))?
            }
        };
        let result = tokio::select! {
            biased;
            _ = exiting.wait_for(|value| *value) => Err(EXITING.into()),
            result = read_timeline(&mut tab, &url, &request, &mut scan, author_deadline, page_limit) => result,
        };
        if (result.is_err() || scan.warning.is_some()) && !*exiting.borrow() {
            tokio::select! {
                _ = exiting.wait_for(|value| *value) => {},
                capture = tab.screenshot() => *image = capture,
            }
        }
        tokio::select! {
            _ = exiting.wait_for(|value| *value) => {},
            _ = sleep(author_delay()) => {},
        }
        if !matches!(timeout(CLOSE_LIMIT, tab.close()).await, Ok(Ok(()))) {
            eprintln!("[XBrowser] 无法确认本次自建窗口已关闭");
        }
        self.previous_window.store(true, Ordering::Relaxed);
        scan.finish(result.err().map(|error| error.to_string()))
    }
}

impl ShortPostSource for XBrowserSource {
    fn fetch(
        &self,
        request: FetchRequest,
    ) -> Pin<Box<dyn Future<Output = ImportResult<FetchResult>> + Send + '_>> {
        Box::pin(async move {
            self.fetch_author(request, &JOBS, PAGE_LIMIT, &mut None)
                .await
        })
    }

    fn fetch_with_capture<'a>(
        &'a self,
        request: FetchRequest,
        image: &'a mut Option<Vec<u8>>,
    ) -> Pin<Box<dyn Future<Output = ImportResult<FetchResult>> + Send + 'a>> {
        Box::pin(self.fetch_author(request, &JOBS, PAGE_LIMIT, image))
    }
}

pub(crate) fn shutdown_x_post_jobs() -> bool {
    JOBS.shutdown(Duration::from_secs(5))
}

fn matches_timeline(raw: &str) -> bool {
    Url::parse(raw).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("x.com")
            && url.path().rsplit('/').next() == Some("UserOriginalsTimeline")
    })
}

async fn read_timeline(
    tab: &mut Tab,
    url: &str,
    request: &FetchRequest,
    scan: &mut Scan,
    author_deadline: Instant,
    page_limit: Duration,
) -> ImportResult<()> {
    tab.watch_responses(matches_timeline);
    let mut deadline = author_deadline.min(Instant::now() + page_limit);
    timeout_at(deadline, tab.navigate(url))
        .await
        .map_err(|_| "XBrowser 打开作者主页超时")?
        .map_err(|_| "XBrowser 无法打开作者主页，请检查网络或页面是否关闭")?;
    let mut page_number = 1;
    loop {
        let body = timeout_at(deadline, next_page(tab, &request.handle, page_number > 1))
            .await
            .map_err(|_| format!("XBrowser 第 {page_number} 页等待超时"))?
            .map_err(|error| format!("XBrowser 第 {page_number} 页：{error}"))?;
        let page =
            parse_page(&body).map_err(|error| format!("XBrowser 第 {page_number} 页：{error}"))?;
        if scan.accept(page, request, page_number) {
            return Ok(());
        }
        deadline = author_deadline.min(Instant::now() + page_limit);
        page_number += 1;
    }
}

async fn next_page(tab: &mut Tab, handle: &str, can_scroll: bool) -> ImportResult<String> {
    let path = format!("/{handle}");
    loop {
        let state = tab
            .evaluate(PAGE_STATE.to_owned())
            .await
            .map_err(|_| "无法读取作者主页，请检查连接或页面是否关闭")?;
        if state["blocked"] == true {
            return Err("X 需要登录或验证，或暂时限制访问".into());
        }
        if state["origin"] != "https://x.com"
            || !state["path"]
                .as_str()
                .is_some_and(|value| value.trim_end_matches('/').eq_ignore_ascii_case(&path))
        {
            return Err("浏览器已离开目标作者主页".into());
        }
        if let Some((_, body)) = tab.next_required_response().await {
            return body.ok_or_else(|| "作者列表响应失败或不可读取".into());
        }
        if can_scroll && state["visible"] == true && !tab.responses_pending() {
            tab.evaluate("window.scrollBy(0, innerHeight * 1.6)".into())
                .await
                .map_err(|_| "无法滚动作者主页，请检查连接或页面是否关闭")?;
        }
        sleep(POLL_INTERVAL).await;
    }
}

#[derive(Default)]
struct Scan {
    posts: Vec<ShortPost>,
    seen: HashSet<String>,
    warning: Option<String>,
}

impl Scan {
    fn accept(&mut self, page: Page, request: &FetchRequest, number: usize) -> bool {
        for entry in page.entries {
            let post = match target_post(&entry, &request.handle) {
                Ok(Some(post)) => post,
                Ok(None) => continue,
                Err(error) => {
                    self.warning
                        .get_or_insert_with(|| format!("XBrowser 第 {number} 页：{error}"));
                    continue;
                }
            };
            if !self.seen.insert(post.id.clone()) {
                continue;
            }
            match request.scope {
                FetchScope::TimeRange { from_ms, to_ms } => {
                    if post.published_ms < from_ms {
                        return true;
                    }
                    if post.published_ms <= to_ms {
                        self.posts.push(post);
                    }
                }
                FetchScope::Count(count) => {
                    self.posts.push(post);
                    if self.posts.len() == count {
                        return true;
                    }
                }
            }
        }
        page.end
    }

    fn finish(self, error: Option<String>) -> ImportResult<FetchResult> {
        let warning = self.warning.or(error);
        if self.posts.is_empty() {
            if let Some(error) = warning {
                return Err(error.into());
            }
        }
        Ok(FetchResult {
            posts: self.posts,
            warning,
        })
    }
}

#[cfg(test)]
pub(crate) mod tests;
