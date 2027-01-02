//! ytd version contract and maintenance state. No database or desktop runtime required.
use crate::{
    models::{
        ytd::{
            YtdCompatibility as Compatibility, YtdDistribution as Distribution, YtdStatus,
            YtdUpdatePhase as Phase,
        },
        ImportResult,
    },
    platforms::ytd::{Cli, Error, YtdVersionInfo},
};
use std::sync::Mutex;
use tokio::sync::{Mutex as AsyncMutex, MutexGuard};

pub const REQUIRED_API_VERSION: u32 = 1;
pub const MIN_YTD_VERSION: &str = "0.3.4";
pub const RECOMMENDED_YTD_VERSION: &str = "0.3.6";
const BUSY: &str = "已有 ytd 检查或更新正在执行";

pub struct YtdManager {
    cli: Cli,
    state: Mutex<YtdStatus>,
    operation: AsyncMutex<()>,
}

impl Default for YtdManager {
    fn default() -> Self {
        Self::new(Cli::default())
    }
}

impl YtdManager {
    pub fn new(cli: Cli) -> Self {
        Self {
            cli,
            operation: AsyncMutex::new(()),
            state: Mutex::new(YtdStatus {
                required_api_version: REQUIRED_API_VERSION,
                min_version: MIN_YTD_VERSION.into(),
                recommended_version: RECOMMENDED_YTD_VERSION.into(),
                installed_version: None,
                installed_revision: None,
                installed_api_version: None,
                distribution: None,
                compatibility: Compatibility::Unknown,
                phase: Phase::Idle,
                latest_version: None,
                latest_revision: None,
                update_available: false,
                can_self_update: false,
                message: None,
                error: None,
            }),
        }
    }

    pub fn status(&self) -> YtdStatus {
        self.state.lock().unwrap().clone()
    }

    fn change(&self, apply: impl FnOnce(&mut YtdStatus)) -> YtdStatus {
        let mut state = self.state.lock().unwrap();
        apply(&mut state);
        state.can_self_update = matches!(
            state.distribution,
            Some(Distribution::Deb | Distribution::TarGz)
        ) && state.update_available
            && !matches!(state.phase, Phase::Checking | Phase::Updating);
        state.clone()
    }

    fn begin(&self) -> ImportResult<MutexGuard<'_, ()>> {
        self.operation.try_lock().map_err(|_| BUSY.into())
    }

    pub async fn probe_local(&self) -> YtdStatus {
        let Ok(_operation) = self.begin() else {
            return self.status();
        };
        self.probe().await
    }

    async fn probe(&self) -> YtdStatus {
        let result = self.cli.version().await;
        self.change(|state| match result {
            Ok(info) => {
                if state.compatibility == Compatibility::Missing {
                    state.message = None;
                }
                state.compatibility = compatibility(&info);
                state.installed_version = Some(info.version.clone());
                state.installed_revision = Some(info.revision);
                state.installed_api_version = Some(info.api_version);
                state.distribution = Some(distribution(&info.distribution));
                state.error = None;
                let caught_up = state
                    .latest_version
                    .as_deref()
                    .and_then(|latest| {
                        Some(
                            (super::version::parse(&info.version).ok()?, info.revision)
                                >= (
                                    super::version::parse(latest).ok()?,
                                    state.latest_revision.unwrap_or(0),
                                ),
                        )
                    })
                    .unwrap_or(false);
                if caught_up {
                    state.update_available = false;
                }
                if caught_up && !matches!(state.phase, Phase::Checking | Phase::Updating) {
                    state.phase = Phase::Current;
                }
            }
            Err(Error::DependencyUnavailable) => {
                state.compatibility = Compatibility::Missing;
                state.installed_version = None;
                state.installed_revision = None;
                state.installed_api_version = None;
                state.distribution = None;
                state.latest_version = None;
                state.latest_revision = None;
                state.update_available = false;
                state.error = None;
                state.message = Some("未检测到 ytd，请先安装视频采集工具 ytd".into());
                if !matches!(state.phase, Phase::Checking | Phase::Updating) {
                    state.phase = Phase::Idle;
                }
            }
            Err(error) => {
                state.compatibility = if state.installed_version.is_some() {
                    Compatibility::Incompatible
                } else {
                    Compatibility::Unknown
                };
                state.error = Some(error_message(
                    error,
                    "无法识别本机 ytd 版本，请检查安装是否完整",
                ));
            }
        })
    }

    pub async fn check_update(&self) -> ImportResult<YtdStatus> {
        let _operation = self.begin()?;
        self.change(|state| {
            state.phase = Phase::Checking;
            state.error = None;
            state.message = None;
        });
        let local = self.probe().await;
        if local.compatibility == Compatibility::Missing {
            return Ok(self.change(|state| state.phase = Phase::Idle));
        }
        if local.error.is_some() {
            return Ok(self.change(|state| state.phase = Phase::Failed));
        }
        Ok(match self.cli.check_update().await {
            Ok(output) => self.change(|state| {
                if let Some(value) = output.distribution {
                    state.distribution = Some(distribution(&value));
                }
                if state.distribution == Some(Distribution::Source) {
                    state.phase = Phase::Current;
                    state.update_available = false;
                    state.latest_version = None;
                    state.latest_revision = None;
                    state.message = output
                        .message
                        .or_else(|| Some("源码版请在 ytd 仓库目录执行 git pull 更新".into()));
                } else {
                    state.latest_version = output.latest;
                    state.latest_revision = output.latest_revision;
                    state.update_available = output.available.unwrap_or(false);
                    state.phase = if state.update_available {
                        Phase::Available
                    } else {
                        Phase::Current
                    };
                    state.message = output.message;
                }
            }),
            Err(error) => self.fail(error, "检查 ytd 更新失败，请稍后重试"),
        })
    }

    pub async fn update(&self) -> ImportResult<YtdStatus> {
        let _operation = self.begin()?;
        if self.status().compatibility == Compatibility::Unknown {
            self.probe().await;
        }
        let state = self.status();
        let refusal = if state.compatibility == Compatibility::Missing {
            Some("未检测到 ytd，请先手动安装")
        } else {
            match state.distribution {
                Some(Distribution::Source) => {
                    Some("源码版不支持直接更新，请在 ytd 仓库目录执行 git pull")
                }
                Some(Distribution::Deb | Distribution::TarGz) if state.can_self_update => None,
                Some(Distribution::Deb | Distribution::TarGz) => Some("请先检查 ytd 更新"),
                _ => Some("当前 ytd 安装方式不支持自动更新"),
            }
        };
        if let Some(message) = refusal {
            self.change(|state| state.error = Some(message.into()));
            return Err(message.into());
        }
        self.change(|state| {
            state.phase = Phase::Updating;
            state.error = None;
            state.message = None;
        });
        match self.cli.run_update().await {
            Ok(output) => {
                self.probe().await;
                Ok(self.change(|state| {
                    if output.updated == Some(true) {
                        state.update_available = false;
                    }
                    state.phase = if state.error.is_some() {
                        Phase::Failed
                    } else if state.compatibility == Compatibility::Missing {
                        Phase::Idle
                    } else if state.update_available {
                        Phase::Available
                    } else {
                        Phase::Current
                    };
                    state.message = output
                        .message
                        .or_else(|| (output.updated == Some(true)).then(|| "ytd 更新完成".into()));
                }))
            }
            Err(error) => {
                let state = self.fail(error, "更新 ytd 失败，请稍后重试");
                Err(state.error.unwrap().into())
            }
        }
    }

    fn fail(&self, error: Error, fallback: &str) -> YtdStatus {
        self.change(|state| {
            state.phase = if state.update_available {
                Phase::Available
            } else {
                Phase::Failed
            };
            state.error = Some(error_message(error, fallback));
        })
    }
}

fn distribution(value: &str) -> Distribution {
    match value {
        "deb" => Distribution::Deb,
        "tar.gz" => Distribution::TarGz,
        "source" => Distribution::Source,
        _ => Distribution::Unknown,
    }
}

fn compatibility(info: &YtdVersionInfo) -> Compatibility {
    let Ok(installed) = super::version::parse(&info.version) else {
        return Compatibility::Incompatible;
    };
    if info.api_version != REQUIRED_API_VERSION
        || installed < super::version::parse(MIN_YTD_VERSION).unwrap()
    {
        Compatibility::Incompatible
    } else if installed < super::version::parse(RECOMMENDED_YTD_VERSION).unwrap() {
        Compatibility::UpdateRecommended
    } else {
        Compatibility::Compatible
    }
}

fn error_message(error: Error, fallback: &str) -> String {
    match error {
        Error::Remote(error, _) => error.message.unwrap_or_else(|| fallback.into()),
        Error::Busy(message) => message.into(),
        Error::Updating => "视频采集引擎 ytd 正在更新，请稍后再试".into(),
        Error::Cancelled => "应用正在退出，已取消 ytd 操作".into(),
        _ => fallback.into(),
    }
}

#[cfg(test)]
mod tests;
