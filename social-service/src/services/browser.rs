use crate::{
    models::{
        browser::{Browser, Settings},
        schedule::{CollectionKind, Schedule},
        ImportResult,
    },
    platforms::browser,
    repositories::browser as settings,
};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        LazyLock, Mutex,
    },
    time::Duration,
};
use tokio::time::{sleep_until, Instant};

#[derive(Default)]
struct Usage {
    busy: HashSet<String>,
    polling: HashSet<String>,
    waiting: HashMap<String, usize>,
}
static USAGE: LazyLock<Mutex<Usage>> = LazyLock::new(Mutex::default);

// 正常任务从申请到拿到浏览器（或取消）期间，空闲轮询不得插队。
struct Waiting(String);
impl Drop for Waiting {
    fn drop(&mut self) {
        let mut usage = USAGE.lock().unwrap();
        let count = usage.waiting.get_mut(&self.0).unwrap();
        *count -= 1;
        if *count == 0 {
            usage.waiting.remove(&self.0);
        }
    }
}

pub(super) fn try_idle(settings: &Settings) -> ImportResult<Option<Use>> {
    let key = browser::collection_key(settings)?;
    let mut usage = USAGE.lock().unwrap();
    if exiting() || usage.waiting.contains_key(&key) || !usage.busy.insert(key.clone()) {
        return Ok(None);
    }
    usage.polling.insert(key.clone());
    Ok(Some(Use(key)))
}

impl Use {
    pub(super) fn should_yield(&self) -> bool {
        exiting() || USAGE.lock().unwrap().waiting.contains_key(&self.0)
    }
}
static EXITING: AtomicBool = AtomicBool::new(false);

pub fn stop_collection_waits() {
    EXITING.store(true, Ordering::Relaxed);
}

pub(super) fn exiting() -> bool {
    EXITING.load(Ordering::Relaxed)
}

#[derive(Debug)]
pub(super) struct WaitStopped;

impl std::fmt::Display for WaitStopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("已停止等待浏览器使用权")
    }
}

impl std::error::Error for WaitStopped {}

// This guard is owned by the whole execution, not by a tab or an author.
pub(super) struct Use(String);

impl Drop for Use {
    fn drop(&mut self) {
        let mut usage = USAGE.lock().unwrap();
        usage.busy.remove(&self.0);
        usage.polling.remove(&self.0);
    }
}

fn backoff() -> impl Iterator<Item = Duration> {
    std::iter::once(Duration::from_secs(30)).chain(std::iter::repeat(Duration::from_secs(60)))
}

pub(super) async fn acquire(
    settings: &Settings,
    ready: impl Fn() -> bool,
    waiting: impl FnOnce() -> bool,
) -> ImportResult<Option<Use>> {
    let key = browser::collection_key(settings)?;
    Ok(acquire_at(key, ready, waiting, backoff()).await)
}

pub(super) async fn acquire_reported(
    settings: &Settings,
    ready: impl Fn() -> bool,
    mut report: impl FnMut(bool) -> bool,
) -> ImportResult<Use> {
    let mut reported = false;
    let permit = acquire(settings, ready, || {
        reported = report(true);
        reported
    })
    .await?;
    let permit = permit.ok_or(WaitStopped)?;
    if reported && !report(false) {
        return Err("无法发送采集进度，已停止任务".into());
    }
    Ok(permit)
}

async fn acquire_at(
    key: String,
    ready: impl Fn() -> bool,
    waiting: impl FnOnce() -> bool,
    delays: impl Iterator<Item = Duration>,
) -> Option<Use> {
    *USAGE
        .lock()
        .unwrap()
        .waiting
        .entry(key.clone())
        .or_default() += 1;
    let _waiting = Waiting(key.clone());
    let mut waiting = Some(waiting);
    for delay in delays {
        if exiting() || !ready() {
            return None;
        }
        let polling = {
            let mut usage = USAGE.lock().unwrap();
            if usage.busy.insert(key.clone()) {
                return Some(Use(key));
            }
            usage.polling.contains(&key)
        };
        if waiting.take().is_some_and(|notify| !notify()) {
            return None;
        }
        let retry_at = Instant::now() + delay;
        while Instant::now() < retry_at {
            if exiting() || !ready() {
                return None;
            }
            // 只有空闲回帖任务会主动让位，其余任务保留原重试间隔。
            if polling && !USAGE.lock().unwrap().polling.contains(&key) {
                break;
            }
            sleep_until(retry_at.min(Instant::now() + Duration::from_millis(200))).await;
        }
    }
    None
}

pub fn load(dir: &Path) -> ImportResult<Settings> {
    settings::load(dir)
}

pub async fn test(settings: Settings, port_file: Option<&Path>) -> Result<String, &'static str> {
    browser::test(settings, port_file).await
}

pub fn open_project_home() -> std::io::Result<()> {
    browser::open("https://github.com/zcb617/PickMeow")
}

pub(super) fn configuration(dir: &Path) -> ImportResult<(Settings, Schedule)> {
    settings::configuration(dir)
}

pub(super) fn youtube_configuration(
    data: &Path,
) -> ImportResult<(
    crate::models::schedule::YoutubePlan,
    Option<std::path::PathBuf>,
)> {
    let (_, schedule) = configuration(data)?;
    Ok((schedule.plan.youtube, schedule.youtube_cookies))
}

pub(super) fn bilibili_configuration(
    data: &Path,
) -> ImportResult<(
    crate::models::schedule::BilibiliPlan,
    Option<std::path::PathBuf>,
)> {
    let (_, schedule) = configuration(data)?;
    Ok((schedule.plan.bilibili, schedule.bilibili_cookies))
}

pub(super) fn validate_cookies(path: &Path) -> ImportResult<()> {
    if !settings::readable_file(path) {
        return Err("Cookies 文件不存在或不可读，请重新选择".into());
    }
    Ok(())
}

pub(super) fn normalize_collection_scope(scope: &mut Vec<CollectionKind>) -> ImportResult<()> {
    if scope.is_empty() {
        return Err("请至少选择一种采集范围".into());
    }
    scope.sort_unstable();
    scope.dedup();
    Ok(())
}

pub(super) fn update_schedule(
    dir: &Path,
    change: impl FnOnce(&Settings, &mut Schedule) -> ImportResult<bool>,
) -> ImportResult<bool> {
    settings::update(dir, |settings, schedule| change(settings, schedule))
}

pub(super) fn save_configuration(
    dir: &Path,
    settings: Settings,
    apply_plan: impl FnOnce(&mut Schedule) -> ImportResult<()>,
) -> ImportResult<()> {
    browser::validate_endpoint(&settings.local_url).map_err(|e| format!("日常浏览器：{e}"))?;
    if settings.active == Browser::Docker || !settings.docker_url.is_empty() {
        browser::validate_endpoint(&settings.docker_url)
            .map_err(|e| format!("Docker 浏览器：{e}"))?;
    }
    settings::update(dir, |current, schedule| {
        *current = settings;
        apply_plan(schedule)?;
        Ok(true)
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[tokio::test]
    async fn browser_backoff_retries_only_at_its_deadlines() {
        assert_eq!(
            backoff().take(4).map(|d| d.as_secs()).collect::<Vec<_>>(),
            [30, 60, 60, 60]
        );
        let key = "backoff-test".to_string();
        let mut owner = acquire_at(key.clone(), || true, || panic!("free"), backoff()).await;
        let attempts = Cell::new(0);
        let waits = Cell::new(0);
        let start = Instant::now();
        let delay = Duration::from_millis(20);
        let delays = [delay, delay * 2, delay * 2].into_iter().inspect(|_| {
            attempts.set(attempts.get() + 1);
            if attempts.get() == 3 {
                drop(owner.take());
            }
        });
        let acquired = acquire_at(
            key,
            || true,
            || {
                waits.set(waits.get() + 1);
                true
            },
            delays,
        )
        .await;
        assert!(acquired.is_some());
        assert_eq!((attempts.get(), waits.get()), (3, 1));
        assert!(start.elapsed() >= delay * 3);
    }

    #[tokio::test]
    async fn browser_aliases_contend_distinct_endpoints_do_not_and_cancel_never_retries(
    ) -> ImportResult<()> {
        let endpoint = std::net::TcpListener::bind("127.0.0.1:0")?;
        let port = endpoint.local_addr()?.port();
        let other = std::net::TcpListener::bind("127.0.0.1:0")?;
        let local = Settings {
            local_url: format!("http://localhost:{port}/"),
            ..Default::default()
        };
        let same = Settings {
            active: Browser::Docker,
            docker_url: format!("http://127.0.0.1:{port}"),
            ..Default::default()
        };
        let different = Settings {
            local_url: format!("http://{}", other.local_addr()?),
            ..Default::default()
        };
        let holder = acquire(&local, || true, || panic!("free")).await?.unwrap();
        let _other = acquire(&different, || true, || panic!("independent endpoint"))
            .await?
            .unwrap();
        let cancel = Cell::new(false);
        assert!(acquire(
            &same,
            || !cancel.get(),
            || {
                cancel.set(true);
                true
            }
        )
        .await?
        .is_none());
        assert!(cancel.get());
        drop(holder);
        let unlocked = acquire(&same, || true, || panic!("released")).await?;
        assert!(unlocked.is_some());
        Ok(())
    }

    #[tokio::test]
    async fn browser_wait_stops_on_desktop_exit() -> ImportResult<()> {
        const CHILD: &str = "SOCIAL_TEST_BROWSER_WAIT_EXIT";
        if std::env::var_os(CHILD).is_none() {
            // Exiting is irreversible; don't set it in the process running the other tests.
            let output = std::process::Command::new(std::env::current_exe()?)
                .env(CHILD, "1")
                .args([
                    "--exact",
                    "services::browser::tests::browser_wait_stops_on_desktop_exit",
                ])
                .output()?;
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stdout)
            );
            return Ok(());
        }
        let endpoint = std::net::TcpListener::bind("127.0.0.1:0")?;
        let settings = Settings {
            local_url: format!("http://{}", endpoint.local_addr()?),
            ..Default::default()
        };
        let owner = acquire(&settings, || true, || panic!("free"))
            .await?
            .unwrap();
        let stopped = acquire(
            &settings,
            || true,
            || {
                stop_collection_waits();
                true
            },
        )
        .await?;
        assert!(stopped.is_none());
        drop(owner);
        assert!(acquire(&settings, || true, || panic!("must not restart"))
            .await?
            .is_none());
        Ok(())
    }

    #[test]
    fn browser_permission_releases_while_unwinding() {
        let key = "unwind-test".to_string();
        let result = std::panic::catch_unwind(|| {
            USAGE.lock().unwrap().busy.insert(key.clone());
            let _guard = Use(key.clone());
            panic!("execution panicked");
        });
        assert!(result.is_err());
        assert!(!USAGE.lock().unwrap().busy.contains(&key));
    }
}
