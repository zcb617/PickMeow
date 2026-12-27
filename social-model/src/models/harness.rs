use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
pub enum HarnessKind {
    Codex,
    Pi,
    Opencode,
    Antigravity,
    ClaudeCode,
}
impl HarnessKind {
    pub const ALL: [Self; 5] = [
        Self::Codex,
        Self::Pi,
        Self::Opencode,
        Self::Antigravity,
        Self::ClaudeCode,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Pi => "Pi",
            Self::Opencode => "OpenCode",
            Self::Antigravity => "Antigravity",
            Self::ClaudeCode => "Claude Code",
        }
    }
}

#[derive(Clone)]
pub struct HarnessEnv {
    pub home: PathBuf,
    pub codex_home: PathBuf,
    pub pi_agent_dir: PathBuf,
    pub xdg_config_home: PathBuf,
    pub path_bins: Vec<PathBuf>,
}
impl HarnessEnv {
    pub fn isolated(home: PathBuf) -> Self {
        Self {
            codex_home: home.join(".codex"),
            pi_agent_dir: home.join(".pi/agent"),
            xdg_config_home: home.join(".config"),
            home,
            path_bins: vec![],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(any(test, feature = "specta"), derive(specta::Type))]
pub enum HarnessStatus {
    NotInstalled,
    NotConfigured,
    Synced,
    Outdated,
    Error,
}

#[derive(Default)]
pub struct ComponentStatus {
    pub configured: bool,
    pub synced: bool,
}

pub struct HarnessItem {
    pub kind: HarnessKind,
    pub installed: bool,
    pub status: HarnessStatus,
    pub mcp: ComponentStatus,
    pub skill: ComponentStatus,
    pub mcp_path: PathBuf,
    pub skill_path: PathBuf,
    pub reasons: Vec<String>,
    pub error: Option<String>,
}
pub struct HarnessOverview {
    pub ready: bool,
    pub service_running: bool,
    pub target_url: String,
    pub items: Vec<HarnessItem>,
}
pub struct HarnessBatchResult {
    pub updated: u32,
    pub failed: u32,
    pub items: Vec<HarnessItem>,
}
