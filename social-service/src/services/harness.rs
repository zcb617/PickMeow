use super::api_config;
use crate::{
    models::{
        api::ApiServiceConfig,
        harness::{
            HarnessBatchResult, HarnessEnv, HarnessItem, HarnessKind, HarnessOverview,
            HarnessStatus,
        },
    },
    repositories::harness::{Install, Location},
};
use std::{
    env,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

const SKILL: &str = include_str!("harness/social-library/SKILL.md");
const INVALID: &str = "请先保存有效的访问 Token（16 至 256 位且无空白）与监听地址";
// Serialize file inspection with writes even across multiple IPC callers.
static OPERATIONS: Mutex<()> = Mutex::new(());
fn lock() -> Result<MutexGuard<'static, ()>, String> {
    OPERATIONS
        .lock()
        .map_err(|_| "代理配置操作异常，请重启应用".into())
}

pub fn local_env(home: PathBuf) -> HarnessEnv {
    fn dir(name: &str, default: PathBuf) -> PathBuf {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or(default)
    }
    let mut e = HarnessEnv::isolated(home);
    e.codex_home = dir("CODEX_HOME", e.codex_home);
    e.pi_agent_dir = dir("PI_CODING_AGENT_DIR", e.pi_agent_dir);
    e.xdg_config_home = dir("XDG_CONFIG_HOME", e.xdg_config_home);
    if let Some(path) = env::var_os("PATH") {
        e.path_bins = env::split_paths(&path)
            .filter(|p| p.is_absolute())
            .collect()
    }
    e
}
struct Target {
    url: String,
    authorization: String,
    ready: bool,
}
impl Target {
    fn from_config(mut config: ApiServiceConfig) -> Self {
        let host = match config.host.as_str() {
            "0.0.0.0" => "127.0.0.1".into(),
            "::" => "[::1]".into(),
            v if v.contains(':') => format!("[{v}]"),
            v => v.to_owned(),
        };
        let url = format!("http://{host}:{}/mcp", config.port);
        // Reuse the listener's strict validation even for pre-configuration while stopped.
        config.enabled = true;
        let ready = !config.token.contains(char::is_whitespace)
            && api_config::validate(config.clone()).is_ok();
        Self {
            url,
            authorization: format!("Bearer {}", config.token),
            ready,
        }
    }
    fn load(data: &Path, require_valid: bool) -> Result<Self, String> {
        let target = Self::from_config(api_config::load(data)?);
        if require_valid && !target.ready {
            return Err(INVALID.into());
        }
        Ok(target)
    }
    fn install(&self) -> Install<'_> {
        Install {
            url: &self.url,
            authorization: &self.authorization,
            skill: SKILL,
        }
    }
    fn inspect(&self, location: &Location) -> HarnessItem {
        let mut item = HarnessItem {
            kind: location.kind(),
            installed: true,
            status: HarnessStatus::NotConfigured,
            mcp_path: location.mcp_path().to_owned(),
            skill_path: location.skill_path().to_owned(),
            mcp: Default::default(),
            skill: Default::default(),
            reasons: vec![],
            error: None,
        };
        let snapshot = match location.read() {
            Err(e) => {
                item.error = Some(e.into());
                item.status = HarnessStatus::Error;
                return item;
            }
            Ok(None) => {
                item.installed = false;
                item.status = HarnessStatus::NotInstalled;
                return item;
            }
            Ok(Some(s)) => s,
        };
        if snapshot.entry.is_none() && snapshot.skill.is_none() {
            return item;
        }
        if let Some(server) = snapshot.entry {
            item.mcp.configured = true;
            if server.url.as_deref() != Some(&self.url) {
                item.reasons.push("端口或 IP 已变更".into())
            }
            if server.authorization.as_deref() != Some(&self.authorization) || !self.ready {
                item.reasons.push("Token 已变更".into())
            }
            if !server.transport_ok {
                item.reasons.push("MCP 类型不匹配".into())
            }
            item.mcp.synced = item.reasons.is_empty();
        } else {
            item.reasons.push("缺少 MCP".into())
        }
        item.skill.configured = snapshot.skill.is_some();
        item.skill.synced = snapshot.skill.as_deref() == Some(SKILL);
        if !item.skill.configured {
            item.reasons.push("缺少 Skill".into())
        } else if !item.skill.synced {
            item.reasons.push("Skill 内容或版本已变更".into())
        }
        item.status = if item.reasons.is_empty() {
            HarnessStatus::Synced
        } else {
            HarnessStatus::Outdated
        };
        item
    }
    fn all(&self, env: &HarnessEnv) -> Vec<HarnessItem> {
        HarnessKind::ALL
            .into_iter()
            .map(|kind| self.inspect(&Location::resolve(env, kind)))
            .collect()
    }
}
pub fn inspect_all(
    data: &Path,
    env: &HarnessEnv,
    service_running: bool,
) -> Result<HarnessOverview, String> {
    let _guard = lock()?;
    let target = Target::load(data, false)?;
    Ok(HarnessOverview {
        ready: target.ready,
        service_running,
        items: target.all(env),
        target_url: target.url,
    })
}
pub fn sync_one(data: &Path, env: &HarnessEnv, kind: HarnessKind) -> Result<HarnessItem, String> {
    let _guard = lock()?;
    let target = Target::load(data, true)?;
    let location = Location::resolve(env, kind);
    location.update(Some(target.install()))?;
    Ok(target.inspect(&location))
}
pub fn remove_one(data: &Path, env: &HarnessEnv, kind: HarnessKind) -> Result<HarnessItem, String> {
    let _guard = lock()?;
    let target = Target::load(data, false)?;
    let location = Location::resolve(env, kind);
    location.update(None)?;
    Ok(target.inspect(&location))
}
pub fn sync_all_installed(data: &Path, env: &HarnessEnv) -> Result<HarnessBatchResult, String> {
    let _guard = lock()?;
    let target = Target::load(data, true)?;
    let mut items = target.all(env);
    let mut updated = 0;
    let mut failed = 0;
    for item in &mut items {
        if matches!(
            item.status,
            HarnessStatus::NotConfigured | HarnessStatus::Outdated
        ) {
            let location = Location::resolve(env, item.kind);
            match location.update(Some(target.install())) {
                Ok(()) => {
                    *item = target.inspect(&location);
                    if item.status == HarnessStatus::Synced {
                        updated += 1
                    }
                }
                Err(e) => {
                    item.error = Some(e.into());
                    item.status = HarnessStatus::Error;
                }
            }
        }
        if item.status == HarnessStatus::Error {
            failed += 1
        }
    }
    Ok(HarnessBatchResult {
        items,
        updated,
        failed,
    })
}

#[cfg(test)]
mod tests;
