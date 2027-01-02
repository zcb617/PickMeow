use crate::{
    models::{
        updates::{Manifest, UpdateAction, UpdatePhase as Phase, UpdateSettings, UpdateStatus},
        ImportResult,
    },
    platforms::updates as platform,
    repositories::updates as store,
};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{oneshot, watch};
use tokio::time::Instant;

#[cfg(test)]
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod tests;

use super::version::parse as version;

struct State {
    status: UpdateStatus,
    manifest: Option<Manifest>,
    cancel: Option<oneshot::Sender<()>>,
}

pub struct Updater {
    data: PathBuf,
    cache: PathBuf,
    current: &'static str,
    release: bool,
    state: Mutex<State>,
    settings_changed: [watch::Sender<(UpdateSettings, Instant)>; 2],
}

impl Updater {
    pub fn new(data: PathBuf, cache: PathBuf, current: &'static str, release: bool) -> Arc<Self> {
        let (settings, error) = match store::settings(&data).and_then(|s| {
            validate(s)?;
            Ok(s)
        }) {
            Ok(s) => (s, None),
            Err(_) => (
                UpdateSettings {
                    auto_check: false,
                    auto_download: false,
                    ytd_auto_check: false,
                    ..UpdateSettings::default()
                },
                Some("读取更新设置失败".to_owned()),
            ),
        };
        let state = State {
            status: UpdateStatus {
                settings,
                phase: Phase::Unchecked,
                latest: None,
                releases: vec![],
                percent: 0,
                error,
            },
            manifest: None,
            cancel: None,
        };
        store::clean_interrupted(&cache);
        let updater = Self {
            data,
            cache,
            current,
            release,
            state: Mutex::new(state),
            settings_changed: std::array::from_fn(|_| watch::channel((settings, Instant::now())).0),
        };
        if let Ok(Some(cached)) = store::cached(&updater.cache) {
            updater.restore(cached);
        }
        Arc::new(updater)
    }

    fn restore(&self, cached: Manifest) {
        let Ok(pkg) = platform::package(&cached) else {
            return;
        };
        let (Ok(latest), Ok(current)) = (version(&cached.version), version(self.current)) else {
            return;
        };
        if latest <= current {
            store::forget(&self.cache, &pkg.filename);
            if latest == current {
                let _ = self.apply(&mut self.state.lock().unwrap(), cached);
            }
            return;
        }
        if store::downloaded(&self.cache, &pkg.filename) {
            let _ = self.apply(&mut self.state.lock().unwrap(), cached);
        }
    }

    pub fn current_version(&self) -> &'static str {
        self.current
    }

    pub fn status(&self) -> UpdateStatus {
        self.state.lock().unwrap().status.clone()
    }

    pub async fn schedule(self: Arc<Self>, ytd: Arc<super::ytd::YtdManager>) {
        tokio::join!(self.schedule_target(None), self.schedule_target(Some(ytd)));
    }

    async fn schedule_target(self: &Arc<Self>, ytd: Option<Arc<super::ytd::YtdManager>>) {
        let mut changes = self.settings_changed[usize::from(ytd.is_some())].subscribe();
        let mut plan = CheckPlan::new(changes.borrow_and_update().0, ytd.is_some(), Instant::now());
        loop {
            tokio::select! {
                _ = async {
                    match plan.next {
                        Some(next) => tokio::time::sleep_until(next).await,
                        None => std::future::pending::<()>().await,
                    }
                } => {
                    // Re-read at the trigger boundary so a saved disable never starts a new check.
                    let settings = self.status().settings;
                    if plan.enabled(settings) {
                        if let Some(manager) = &ytd {
                            let _ = self.check_ytd(manager).await;
                        } else {
                            let _ = self.check(platform::LATEST).await;
                        }
                    }
                    plan.completed(Instant::now());
                }
                changed = changes.changed() => {
                    if changed.is_err() { return; }
                    let (settings, effective_at) = *changes.borrow_and_update();
                    plan.configure(settings, effective_at);
                }
            }
        }
    }

    /// Manual and background YTD checks share the saved auto-action rule.
    pub async fn check_ytd(
        &self,
        manager: &super::ytd::YtdManager,
    ) -> ImportResult<crate::models::ytd::YtdStatus> {
        let checked = manager.check_update().await?;
        if checked.error.is_none()
            && checked.can_self_update
            && self.status().settings.ytd_auto_download
        {
            manager.update().await
        } else {
            Ok(checked)
        }
    }

    pub async fn configure_with_ytd(
        self: &Arc<Self>,
        settings: UpdateSettings,
        manager: &super::ytd::YtdManager,
    ) -> ImportResult<()> {
        let enabled = settings.ytd_auto_download && !self.status().settings.ytd_auto_download;
        self.configure(settings)?;
        if enabled && manager.status().can_self_update {
            manager.update().await?;
        }
        Ok(())
    }

    pub fn configure(self: &Arc<Self>, settings: UpdateSettings) -> ImportResult<()> {
        validate(settings)?;
        let mut state = self.state.lock().unwrap();
        store::save(&self.data, settings).map_err(|_| "保存更新设置失败")?;
        let previous = state.status.settings;
        let enabled = settings.auto_download && !previous.auto_download;
        state.status.settings = settings;
        let effective_at = Instant::now();
        // Wake only the changed target and retain save time even if its check is still running.
        for (index, changed) in [
            previous.auto_check != settings.auto_check
                || previous.check_interval_hours != settings.check_interval_hours,
            previous.ytd_auto_check != settings.ytd_auto_check
                || previous.ytd_check_interval_hours != settings.ytd_check_interval_hours,
        ]
        .into_iter()
        .enumerate()
        {
            if changed {
                self.settings_changed[index].send_replace((settings, effective_at));
            }
        }
        if enabled && state.status.phase == Phase::Available {
            self.start(&mut state)?;
        }
        Ok(())
    }

    pub async fn run(
        self: &Arc<Self>,
        action: UpdateAction,
        exit: impl FnOnce(),
    ) -> ImportResult<()> {
        match action {
            UpdateAction::Check => self.check(platform::LATEST).await,
            UpdateAction::Download => self.start(&mut self.state.lock().unwrap()),
            UpdateAction::Cancel => {
                let mut state = self.state.lock().unwrap();
                let cancel = state.cancel.take().ok_or("没有正在下载的更新")?;
                let _ = cancel.send(());
                Ok(())
            }
            UpdateAction::Install => self.install(exit).await,
        }
    }

    fn apply(&self, state: &mut State, mut manifest: Manifest) -> ImportResult<()> {
        let current = version(self.current)?;
        let latest = version(&manifest.version)?;
        let mut releases = vec![];
        for entry in &manifest.releases {
            let n = version(&entry.version)?;
            if n > current && n <= latest {
                releases.push((n, entry.clone()));
            }
        }
        releases.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
        releases.dedup_by_key(|(n, _)| *n);
        let phase = if latest <= current {
            Phase::Current
        } else {
            let pkg = platform::package(&manifest)?;
            if store::downloaded(&self.cache, &pkg.filename) {
                Phase::Ready
            } else {
                Phase::Available
            }
        };
        state.status.releases = releases.into_iter().map(|(_, r)| r).collect();
        state.status.latest = Some(if latest < current {
            self.current.to_string()
        } else {
            manifest.version.clone()
        });
        state.status.phase = phase;
        state.status.percent = if phase == Phase::Ready { 100 } else { 0 };
        manifest.releases.clone_from(&state.status.releases);
        state.manifest = Some(manifest);
        Ok(())
    }

    async fn check(self: &Arc<Self>, url: &str) -> ImportResult<()> {
        let old = {
            let mut state = self.state.lock().unwrap();
            let old = state.status.phase;
            if matches!(
                old,
                Phase::Checking | Phase::Downloading | Phase::Installing
            ) {
                return Err("已有更新操作正在执行".into());
            }
            state.status.phase = Phase::Checking;
            state.status.error = None;
            old
        };
        let response = platform::fetch(url).await;
        let mut state = self.state.lock().unwrap();
        if response
            .and_then(|manifest| self.apply(&mut state, manifest))
            .is_err()
        {
            state.status.phase = if matches!(old, Phase::Ready | Phase::Available) {
                old
            } else {
                Phase::Failed
            };
            state.status.error = Some("检查更新失败，请稍后重试".into());
        } else if state.status.phase == Phase::Available && state.status.settings.auto_download {
            self.start(&mut state)?;
        }
        Ok(())
    }

    fn start(self: &Arc<Self>, state: &mut State) -> ImportResult<()> {
        if state.status.phase != Phase::Available {
            return Err("没有可下载的更新".into());
        }
        let manifest = state.manifest.clone().ok_or("请先检查更新")?;
        let (tx, rx) = oneshot::channel();
        state.cancel = Some(tx);
        state.status.phase = Phase::Downloading;
        state.status.error = None;
        state.status.percent = 0;
        let updater = self.clone();
        tokio::spawn(async move {
            let result = tokio::select! {
                biased;
                _=rx=>None,
                result=updater.transfer(&manifest)=>Some(result),
            };
            let mut state = updater.state.lock().unwrap();
            state.cancel = None;
            state.status.phase = Phase::Available;
            match result {
                Some(Ok(())) => {
                    state.status.phase = Phase::Ready;
                    state.status.percent = 100;
                }
                Some(Err(_)) => state.status.error = Some("下载更新失败，请重试".into()),
                None => state.status.percent = 0,
            }
        });
        Ok(())
    }

    async fn transfer(&self, manifest: &Manifest) -> ImportResult<()> {
        let pkg = platform::package(manifest)?;
        let mut file = store::Transfer::begin(&self.cache)?;
        platform::download(pkg, |bytes, percent| {
            file.append(bytes)?;
            self.state.lock().unwrap().status.percent = percent;
            Ok(())
        })
        .await?;
        let previous = store::cached(&self.cache).ok().flatten();
        file.finish(&self.cache, &pkg.filename)?;
        store::remember(&self.cache, manifest)?;
        if let Some(old) =
            previous.filter(|m| m.version != manifest.version && version(&m.version).is_ok())
        {
            if let Ok(old_package) = platform::package(&old) {
                store::remove_package(&self.cache, &old_package.filename);
            }
        }
        Ok(())
    }

    fn begin_install(&self) -> ImportResult<PathBuf> {
        if !self.release {
            return Err("仅正式版支持安装更新".into());
        }
        let mut state = self.state.lock().unwrap();
        if state.status.phase != Phase::Ready {
            return Err("更新尚未下载完成".into());
        }
        let pkg = platform::package(state.manifest.as_ref().ok_or("请先检查更新")?)?;
        if !store::downloaded(&self.cache, &pkg.filename) {
            state.status.phase = Phase::Available;
            return Err("安装包已被清理，请重新下载".into());
        }
        let path = self.cache.join(&pkg.filename);
        state.status.phase = Phase::Installing;
        Ok(path)
    }

    async fn install(&self, exit: impl FnOnce()) -> ImportResult<()> {
        let path = self.begin_install()?;
        let result = tokio::task::spawn_blocking(move || platform::install(&path))
            .await
            .unwrap_or_else(|_| Err("系统安装程序异常".into()));
        if let Err(err) = result {
            let mut state = self.state.lock().unwrap();
            state.status.phase = Phase::Ready;
            return Err(err);
        }
        exit();
        Ok(())
    }
}

fn validate(settings: UpdateSettings) -> ImportResult<()> {
    if settings.check_interval_hours == 0 || settings.ytd_check_interval_hours == 0 {
        return Err("检查间隔须为正整数小时".into());
    }
    Ok(())
}

// Each existing background loop owns only its target's deadline. No persisted schedule is needed.
struct CheckPlan {
    ytd: bool,
    settings: UpdateSettings,
    startup: bool,
    next: Option<Instant>,
}
impl CheckPlan {
    fn new(settings: UpdateSettings, ytd: bool, now: Instant) -> Self {
        Self {
            ytd,
            settings,
            startup: true,
            next: Some(now + Duration::from_secs(30)),
        }
    }
    fn enabled(&self, settings: UpdateSettings) -> bool {
        if self.ytd {
            settings.ytd_auto_check
        } else {
            settings.auto_check
        }
    }
    fn interval(&self, settings: UpdateSettings) -> u32 {
        if self.ytd {
            settings.ytd_check_interval_hours
        } else {
            settings.check_interval_hours
        }
    }
    fn completed(&mut self, now: Instant) {
        self.startup = false;
        self.next = self
            .enabled(self.settings)
            .then(|| now + Duration::from_secs(u64::from(self.interval(self.settings)) * 3600));
    }
    fn configure(&mut self, settings: UpdateSettings, now: Instant) {
        self.settings = settings;
        if !self.startup {
            self.completed(now);
        }
    }
}
