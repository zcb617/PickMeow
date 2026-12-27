//! One immutable runtime selection per application process. No environment or file I/O.
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Runtime {
    Dev,
    Test,
    Release,
}

static RUNTIME: OnceLock<Runtime> = OnceLock::new();

pub struct RuntimeConfig;

impl RuntimeConfig {
    /// Called by the application entry point before starting any services.
    pub fn init(mode: Runtime) -> Result<(), &'static str> {
        RUNTIME
            .set(mode)
            .map_err(|_| "运行环境已初始化，禁止重复设置")
    }

    /// Missing initialization is a startup error, never a reason to select the daily database.
    pub fn get() -> Runtime {
        *RUNTIME.get().expect("运行环境尚未初始化")
    }

    pub fn is_dev() -> bool {
        Self::get() == Runtime::Dev
    }

    pub fn is_test() -> bool {
        Self::get() == Runtime::Test
    }

    pub fn is_release() -> bool {
        Self::get() == Runtime::Release
    }
}
