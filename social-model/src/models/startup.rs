use std::path::PathBuf;

pub struct StartupEnv {
    pub autostart_dir: PathBuf,
    pub exe: Option<PathBuf>,
}

impl StartupEnv {
    pub fn isolated(root: PathBuf, exe: Option<PathBuf>) -> Self {
        Self {
            autostart_dir: root.join("autostart"),
            exe,
        }
    }
}

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub struct StartupSettings {
    pub auto_start: bool,
    pub start_minimized: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum StartupAvailability {
    Available,
    NonReleaseRuntime,
    UnsupportedPlatform,
}

#[derive(Debug, PartialEq, Eq)]
pub struct StartupState {
    pub availability: StartupAvailability,
    pub settings: StartupSettings,
}
