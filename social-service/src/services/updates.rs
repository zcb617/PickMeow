use crate::{
    models::{
        updates::{Manifest, UpdateAction, UpdatePhase as Phase, UpdateSettings, UpdateStatus},
        ImportResult,
    },
    platforms::updates as platform,
    repositories::updates as store,
    services::{archive, short_post, youtube},
};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::oneshot;

#[cfg(test)]
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod tests;

fn reserve_tasks(data: &std::path::Path) -> ImportResult<Box<dyn Send + Sync>> {
    let articles = archive::reserve_for_update(data)?;
    let posts = short_post::try_lease(data)?.ok_or("正在采集 X 短文")?;
    let videos = youtube::reserve_for_update(data)?;
    Ok(Box::new((articles, posts, videos)))
}

fn version(value: &str) -> ImportResult<[u64; 3]> {
    let mut parts = value.split('.');
    let mut result = [0; 3];
    for n in &mut result {
        let part = parts.next().ok_or("版本号不完整")?;
        *n = part.parse()?;
        if n.to_string() != part {
            return Err("版本号格式错误".into());
        }
    }
    if parts.next().is_some() {
        return Err("版本号格式错误".into());
    }
    Ok(result)
}

struct State {
    status: UpdateStatus,
    manifest: Option<Manifest>,
    cancel: Option<oneshot::Sender<()>>,
    // Retain the task reservations until the old process exits.
    reservations: Option<Box<dyn Send + Sync>>,
}

pub struct Updater {
    data: PathBuf,
    cache: PathBuf,
    current: &'static str,
    release: bool,
    state: Mutex<State>,
}

impl Updater {
    pub fn new(data: PathBuf, cache: PathBuf, current: &'static str, release: bool) -> Arc<Self> {
        let (settings, error) = match store::settings(&data) {
            Ok(s) => (s, None),
            Err(_) => (
                UpdateSettings {
                    auto_check: false,
                    auto_download: false,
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
            reservations: None,
        };
        store::clean_interrupted(&cache);
        let updater = Self {
            data,
            cache,
            current,
            release,
            state: Mutex::new(state),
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

    pub fn status(&self) -> UpdateStatus {
        self.state.lock().unwrap().status.clone()
    }

    pub async fn schedule(self: Arc<Self>) {
        tokio::time::sleep(Duration::from_secs(30)).await;
        loop {
            if self.status().settings.auto_check {
                let _ = self.check(platform::LATEST).await;
            }
            tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
        }
    }

    pub fn configure(self: &Arc<Self>, settings: UpdateSettings) -> ImportResult<()> {
        let mut state = self.state.lock().unwrap();
        store::save(&self.data, settings).map_err(|_| "保存更新设置失败")?;
        let enabled = settings.auto_download && !state.status.settings.auto_download;
        state.status.settings = settings;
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

    async fn install(&self, exit: impl FnOnce()) -> ImportResult<()> {
        if !self.release {
            return Err("仅正式版支持安装更新".into());
        }
        let path = {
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
            state.reservations = Some(reserve_tasks(&self.data)?);
            state.status.phase = Phase::Installing;
            path
        };
        let result = tokio::task::spawn_blocking(move || platform::install(&path))
            .await
            .unwrap_or_else(|_| Err("系统安装程序异常".into()));
        if let Err(err) = result {
            let mut state = self.state.lock().unwrap();
            state.status.phase = Phase::Ready;
            state.reservations = None;
            return Err(err);
        }
        exit();
        Ok(())
    }
}
