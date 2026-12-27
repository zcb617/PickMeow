//! Native client locations and file formats. No database access or token policy here.
mod config;
mod files;
use crate::models::harness::{HarnessEnv, HarnessKind};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub const SERVER: &str = "social-workspace";
const SKILL_DIR: &str = "social-library";
pub type Result<T> = std::result::Result<T, &'static str>;

pub struct Location {
    kind: HarnessKind,
    mcp: PathBuf,
    skill: PathBuf,
    root: PathBuf,
    home: PathBuf,
    detected: bool,
}
pub struct Entry {
    pub url: Option<String>,
    pub authorization: Option<String>,
    pub transport_ok: bool,
}
pub struct Snapshot {
    pub entry: Option<Entry>,
    pub skill: Option<String>,
}
pub struct Install<'a> {
    pub url: &'a str,
    pub authorization: &'a str,
    pub skill: &'a str,
}

fn executable(dir: &Path, name: &str) -> bool {
    #[cfg(windows)]
    let suffixes = [".exe", ".cmd", ".bat", ""];
    #[cfg(not(windows))]
    let suffixes = [""];
    suffixes.iter().any(|suffix| {
        let Ok(m) = fs::metadata(dir.join(format!("{name}{suffix}"))) else {
            return false;
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if m.permissions().mode() & 0o111 == 0 {
                return false;
            }
        }
        m.is_file()
    })
}
impl Location {
    pub fn resolve(env: &HarnessEnv, kind: HarnessKind) -> Self {
        let (root, file, bin) = match kind {
            HarnessKind::Codex => (env.codex_home.clone(), "config.toml", "codex"),
            HarnessKind::Pi => (env.pi_agent_dir.clone(), "mcp.json", "pi"),
            HarnessKind::Opencode => {
                let standard = env.xdg_config_home.join("opencode");
                let legacy = env.home.join(".opencode");
                let root = if matches!(standard.try_exists(), Ok(false)) && legacy.is_dir() {
                    legacy
                } else {
                    standard
                };
                (root, "opencode.json", "opencode")
            }
            HarnessKind::Antigravity => (env.home.join(".gemini/config"), "mcp_config.json", "agy"),
            HarnessKind::ClaudeCode => (env.home.join(".claude"), ".claude.json", "claude"),
        };
        let mcp = if kind == HarnessKind::ClaudeCode {
            env.home.join(file)
        } else {
            root.join(file)
        };
        let detected = root.is_dir()
            || mcp.is_file()
            || (kind == HarnessKind::Antigravity && env.home.join(".gemini").is_dir())
            || env.path_bins.iter().any(|d| executable(d, bin));
        Self {
            kind,
            mcp,
            skill: root.join("skills").join(SKILL_DIR).join("SKILL.md"),
            root,
            home: env.home.clone(),
            detected,
        }
    }
    pub fn kind(&self) -> HarnessKind {
        self.kind
    }
    pub fn mcp_path(&self) -> &Path {
        &self.mcp
    }
    pub fn skill_path(&self) -> &Path {
        &self.skill
    }
    fn check(&self) -> Result<bool> {
        // Reject links inside the managed path, including intermediate .pi or .gemini directories.
        if let Ok(relative) = self.root.strip_prefix(&self.home) {
            let mut path = self.home.clone();
            for part in relative.components() {
                path.push(part);
                files::directory(&path)?;
            }
        } else {
            files::directory(&self.root)?;
        }
        if !self.detected {
            return Ok(false);
        }
        files::directory(&self.root.join("skills"))?;
        files::directory(self.skill.parent().unwrap())?;
        if self.kind == HarnessKind::Opencode
            && !self
                .mcp
                .try_exists()
                .map_err(|_| "无法检测 OpenCode 配置")?
            && self
                .mcp
                .with_extension("jsonc")
                .try_exists()
                .map_err(|_| "无法检测 JSONC")?
        {
            return Err("检测到 opencode.jsonc，请先手动合并到标准 JSON，以保留注释和原配置");
        }
        Ok(true)
    }
    pub fn read(&self) -> Result<Option<Snapshot>> {
        if !self.check()? {
            return Ok(None);
        }
        let source = files::read(&self.mcp)?;
        let config = config::Config::parse(self.kind, source.as_deref())?;
        let entry = config.entry(self.kind)?;
        Ok(Some(Snapshot {
            entry,
            skill: files::read(&self.skill)?,
        }))
    }
    pub fn update(&self, install: Option<Install<'_>>) -> Result<()> {
        if !self.check()? {
            return Err("未检测到该客户端");
        }
        let before = files::read(&self.mcp)?;
        let mut config = config::Config::parse(self.kind, before.as_deref())?;
        let exists = config.entry(self.kind)?.is_some();
        let skill = files::read(&self.skill)?;
        let changed = if install.is_some() || exists {
            let next = config.edit(self.kind, install.as_ref())?;
            files::replace(&self.mcp, before.as_deref(), &next)?;
            (before.as_deref() != Some(&next)).then_some(next)
        } else {
            None
        };
        let result = match install {
            Some(target) => files::replace(&self.skill, skill.as_deref(), target.skill),
            None => files::remove_skill(&self.skill),
        };
        if let (Err(_), Some(next)) = (&result, changed) {
            files::restore(&self.mcp, &next, before.as_deref())
                .map_err(|_| "Skill 操作失败，配置回滚失败，请核对同目录备份")?;
        }
        result
    }
}
