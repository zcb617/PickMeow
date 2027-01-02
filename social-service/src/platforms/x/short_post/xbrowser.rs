mod parse;
pub(in crate::platforms::x) use parse::{count, parse_post, tweet};
mod shutdown;

use crate::{
    models::{
        browser::Settings,
        short_post::{FetchRequest, FetchResult, FetchScope, ShortPost},
        ImportResult,
    },
    platforms::x::profile,
};
use parse::{parse_page, target_post, Page};
pub(crate) use shutdown::JOBS;
use shutdown::{Jobs, EXITING};
use social_common::browser::cdp::Tab;
use std::{
    collections::HashSet,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tokio::time::{sleep, timeout, timeout_at, Instant};
use url::Url;

const AUTHOR_LIMIT: Duration = Duration::from_secs(210);
pub(crate) const PAGE_LIMIT: Duration = Duration::from_secs(30);
const POLL_INTERVAL: Duration = Duration::from_millis(1200);
const CLOSE_LIMIT: Duration = Duration::from_secs(3);
pub(in crate::platforms::x) const PAGE_STATE: &str = r#"(() => {
    const visible = selector => [...document.querySelectorAll(selector)].filter(node => node.getClientRects().length);
    const gate = visible('[data-testid=loginButton],[data-testid=LoginForm_Login_Button],[data-testid=OCF_CallToAction_Button],[data-testid=sheetDialog] input,iframe[src*="captcha" i],iframe[title*="challenge" i]').length > 0;
    const alerts = visible('[role=alert],[data-testid=error-detail],[data-testid=emptyState]').map(node => node.innerText).join(' ');
    return {origin:location.origin, path:location.pathname, visible:document.visibilityState === 'visible',
        blocked: gate || /^\/(login|account\/access|i\/flow)(?:\/|$)/.test(location.pathname) || /rate limit|too many requests|请求过多|次数限制|超过频率|利用制限|verify you are human|验证你是人类|log in to continue|登录后继续/i.test(alerts)};
})()"#;

pub(in crate::platforms::x) fn author_delay() -> Duration {
    Duration::from_millis(2000 + getrandom::u64().unwrap_or_default() % 3001)
}

fn post_author_delay() -> Duration {
    Duration::from_millis(5000 + getrandom::u64().unwrap_or_default() % 5001)
}

/// 一轮短文任务共用同一窗口，切换作者或原帖前随机停顿，退出时打断等待。
#[derive(Default)]
pub(crate) struct BatchWindow {
    tab: Option<Tab>,
    job: Option<shutdown::Job<'static>>,
}
impl BatchWindow {
    async fn page(
        &mut self,
        settings: &Settings,
        port: Option<&Path>,
        delay: fn() -> Duration,
    ) -> ImportResult<(&mut Tab, tokio::sync::watch::Receiver<bool>)> {
        let job = match &self.job {
            Some(job) => job,
            None => self.job.insert(JOBS.begin()?),
        };
        let mut exiting = job.exiting();
        let tab = tokio::select! {
            biased;
            _ = exiting.wait_for(|value| *value) => return Err(EXITING.into()),
            result = self.open_or_wait(settings, port, delay) => result?,
        };
        Ok((tab, exiting))
    }

    async fn open_or_wait(
        &mut self,
        settings: &Settings,
        port: Option<&Path>,
        delay: fn() -> Duration,
    ) -> ImportResult<&mut Tab> {
        match &mut self.tab {
            Some(tab) => {
                sleep(delay()).await;
                Ok(tab)
            }
            empty @ None => {
                let tab = timeout(PAGE_LIMIT, Tab::open_window(settings.clone(), port))
                    .await
                    .map_err(|_| "XBrowser 连接浏览器超时")??;
                Ok(empty.insert(tab))
            }
        }
    }

    pub(crate) async fn replies(
        &mut self,
        settings: &Settings,
        port: Option<&Path>,
        query: super::super::replies::Query<'_>,
        yield_to_task: impl std::future::Future<Output = ()>,
        on_page: impl FnMut(&[ShortPost]) -> ImportResult<()>,
    ) -> ImportResult<Option<Option<u64>>> {
        let (tab, mut exiting) = self.page(settings, port, author_delay).await?;
        tokio::select! {
            _ = exiting.wait_for(|value| *value) => Err(EXITING.into()),
            _ = yield_to_task => Ok(None),
            result = super::super::replies::read(tab, query, on_page) => result.map(Some),
        }
    }
    pub(crate) async fn author(
        &mut self,
        settings: &Settings,
        port: Option<&Path>,
        request: FetchRequest,
        image: &mut Option<Vec<u8>>,
    ) -> ImportResult<FetchResult> {
        let url = profile(&request.handle)?;
        let (tab, mut exiting) = self.page(settings, port, post_author_delay).await?;
        scan_author(
            tab,
            &url,
            &request,
            Instant::now() + AUTHOR_LIMIT,
            PAGE_LIMIT,
            image,
            &mut exiting,
        )
        .await
    }
    pub(crate) async fn close(self) {
        self.close_inner(true).await;
    }
    pub(crate) async fn release(self) {
        self.close_inner(false).await;
    }
    async fn close_inner(self, pause: bool) {
        if let (Some(tab), Some(job)) = (self.tab, self.job) {
            if pause {
                let mut exiting = job.exiting();
                tokio::select! {
                    _ = exiting.wait_for(|value| *value) => {},
                    _ = sleep(author_delay()) => {},
                }
            }
            if !matches!(timeout(CLOSE_LIMIT, tab.close()).await, Ok(Ok(()))) {
                eprintln!("[XBrowser] 无法确认本次自建窗口已关闭");
            }
        }
    }
}

pub(crate) async fn fetch_author(
    settings: &Settings,
    port_file: Option<&Path>,
    previous_window: &AtomicBool,
    request: FetchRequest,
    jobs: &Jobs,
    page_limit: Duration,
    image: &mut Option<Vec<u8>>,
) -> ImportResult<FetchResult> {
    if request.scope == FetchScope::Count(0) {
        return Scan::default().finish(None);
    }
    let url = profile(&request.handle)?;
    let job = jobs.begin()?;
    let mut exiting = job.exiting();
    if previous_window.swap(false, Ordering::Relaxed) {
        tokio::select! {
            _ = exiting.wait_for(|value| *value) => return Err(EXITING.into()),
            _ = sleep(post_author_delay()) => {},
        }
    }
    let author_deadline = Instant::now() + AUTHOR_LIMIT;
    let mut tab = tokio::select! {
        biased;
        _ = exiting.wait_for(|value| *value) => return Err(EXITING.into()),
        tab = timeout_at(author_deadline, Tab::open_window(settings.clone(), port_file)) => {
            tab.map_err(|_| "XBrowser 连接浏览器超时")?
                .map_err(|error| format!("XBrowser 无法打开独立窗口：{error}"))?
        }
    };
    let result = scan_author(
        &mut tab,
        &url,
        &request,
        author_deadline,
        page_limit,
        image,
        &mut exiting,
    )
    .await;
    tokio::select! {
        _ = exiting.wait_for(|value| *value) => {},
        _ = sleep(author_delay()) => {},
    }
    if !matches!(timeout(CLOSE_LIMIT, tab.close()).await, Ok(Ok(()))) {
        eprintln!("[XBrowser] 无法确认本次自建窗口已关闭");
    }
    previous_window.store(true, Ordering::Relaxed);
    result
}
async fn scan_author(
    tab: &mut Tab,
    url: &str,
    request: &FetchRequest,
    author_deadline: Instant,
    page_limit: Duration,
    image: &mut Option<Vec<u8>>,
    exiting: &mut tokio::sync::watch::Receiver<bool>,
) -> ImportResult<FetchResult> {
    let mut scan = Scan::default();
    let result = tokio::select! {
        biased;
        _ = exiting.wait_for(|value| *value) => Err(EXITING.into()),
        result = read_timeline(tab,url,request,&mut scan,author_deadline,page_limit) => result,
    };
    if (result.is_err() || scan.warning.is_some()) && !*exiting.borrow() {
        tokio::select! {
            _ = exiting.wait_for(|value| *value) => {},
            capture = tab.screenshot() => *image = capture,
        }
    }
    scan.finish(result.err().map(|error| error.to_string()))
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
