use super::cli::{CliError, Envelope, Invocation, InvocationDir, POLL};
use serde::Deserialize;
use std::{
    fs::{self, File},
    io::{self, BufReader, Seek},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};
use tokio::time::sleep;

// First-time `--auto-prepare` may clone and build bgutil-ytdlp-pot-provider via npm/tsc.
const STARTUP_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct YtdPolicy {
    pub(super) provider_url: Option<String>,
    pub(super) cookies: Option<PathBuf>,
}

#[derive(Deserialize)]
struct ReadyInfo {
    url: String,
}

struct RunningServer {
    url: String,
    child: Invocation,
    _dir: InvocationDir,
}

impl RunningServer {
    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

#[derive(Default)]
struct ManagerState {
    exiting: bool,
    active: usize,
    server: Option<RunningServer>,
}

#[derive(Default)]
pub(super) struct PoTokenManager {
    state: Mutex<ManagerState>,
    start_lock: tokio::sync::Mutex<()>,
}

static PO_TOKEN: LazyLock<Arc<PoTokenManager>> = LazyLock::new(Arc::default);

pub(super) fn shutdown() {
    PO_TOKEN.shutdown();
}

impl PoTokenManager {
    pub(super) fn shutdown(&self) {
        let server = {
            let mut state = self.state.lock().unwrap();
            state.exiting = true;
            state.server.take()
        };
        drop(server);
    }

    fn release(&self) {
        let server = {
            let mut state = self.state.lock().unwrap();
            state.active = state.active.saturating_sub(1);
            if state.active == 0 {
                state.server.take()
            } else {
                None
            }
        };
        drop(server);
    }

    fn is_exiting(&self) -> bool {
        self.state.lock().unwrap().exiting
    }
}

pub struct PoTokenSession {
    policy: YtdPolicy,
    manager: Option<Arc<PoTokenManager>>,
}

impl PoTokenSession {
    pub fn disabled() -> Self {
        Self {
            policy: YtdPolicy::default(),
            manager: None,
        }
    }

    pub fn policy(&self) -> &YtdPolicy {
        &self.policy
    }

    pub async fn acquire(enabled: bool, cookies: Option<PathBuf>) -> Result<Self, String> {
        let mut session = if enabled {
            Self::acquire_with(
                PO_TOKEN.clone(),
                Path::new("ytd"),
                &std::env::temp_dir(),
                STARTUP_TIMEOUT,
            )
            .await?
        } else {
            Self::disabled()
        };
        session.policy.cookies = cookies;
        Ok(session)
    }

    pub(super) async fn acquire_with(
        manager: Arc<PoTokenManager>,
        executable: &Path,
        temp_root: &Path,
        timeout: Duration,
    ) -> Result<Self, String> {
        let _guard = manager.start_lock.lock().await;
        {
            let mut state = manager.state.lock().unwrap();
            if state.exiting {
                return Err("应用正在退出，已取消启动 PO Token 验证服务".into());
            }
            if let Some(server) = state.server.as_mut() {
                if server.is_alive() {
                    let url = server.url.clone();
                    state.active += 1;
                    return Ok(Self {
                        policy: YtdPolicy {
                            provider_url: Some(url),
                            cookies: None,
                        },
                        manager: Some(manager.clone()),
                    });
                }
                state.server = None;
            }
        }

        let server = spawn_and_wait(&manager, executable, temp_root, timeout).await?;
        let url = server.url.clone();
        {
            let mut state = manager.state.lock().unwrap();
            if state.exiting {
                drop(state);
                drop(server);
                return Err("应用正在退出，已取消启动 PO Token 验证服务".into());
            }
            state.server = Some(server);
            state.active += 1;
        }
        drop(_guard);
        Ok(Self {
            policy: YtdPolicy {
                provider_url: Some(url),
                cookies: None,
            },
            manager: Some(manager),
        })
    }
}

impl Drop for PoTokenSession {
    fn drop(&mut self) {
        if let Some(manager) = self.manager.take() {
            manager.release();
        }
    }
}

fn read_cli_error(output: &mut File) -> Option<String> {
    output.rewind().ok()?;
    let envelope: Envelope<serde_json::Value> =
        serde_json::from_reader(BufReader::new(output)).ok()?;
    let error: CliError = envelope.error?;
    error
        .message
        .filter(|m| !m.trim().is_empty())
        .or(error.detail)
}

fn read_stderr_tail(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    text.lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| line.chars().take(240).collect())
}

fn parse_ready_url(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let ready: ReadyInfo = serde_json::from_str(&raw).ok()?;
    let url = ready.url.trim().trim_end_matches('/').to_owned();
    (!url.is_empty()).then_some(url)
}

async fn spawn_and_wait(
    manager: &PoTokenManager,
    executable: &Path,
    temp_root: &Path,
    timeout: Duration,
) -> Result<RunningServer, String> {
    let dir = InvocationDir::create(temp_root)
        .map_err(|_| "PO Token 验证服务启动失败：无法创建临时目录".to_owned())?;
    let ready_path: PathBuf = dir.path().join("ready.json");
    let stdout_path = dir.path().join("stdout.json");
    let stderr_path = dir.path().join("stderr.log");

    let mut stdout_file = File::options()
        .create_new(true)
        .write(true)
        .read(true)
        .open(&stdout_path)
        .map_err(|_| "PO Token 验证服务启动失败：无法创建输出文件".to_owned())?;
    let stderr_file = File::options()
        .create_new(true)
        .write(true)
        .read(true)
        .open(&stderr_path)
        .map_err(|_| "PO Token 验证服务启动失败：无法创建日志文件".to_owned())?;

    let mut command = Command::new(executable);
    command
        .args([
            "po-token",
            "serve",
            "--port",
            "0",
            "--auto-prepare",
            "--ready-file",
        ])
        .arg(&ready_path)
        .arg("--json")
        .env("TMPDIR", dir.path())
        .env("TEMP", dir.path())
        .env("TMP", dir.path())
        .stdin(Stdio::null())
        .stdout(
            stdout_file
                .try_clone()
                .map_err(|_| "PO Token 验证服务启动失败：无法复制输出句柄".to_owned())?,
        )
        .stderr(stderr_file);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }

    if manager.is_exiting() {
        return Err("应用正在退出，已取消启动 PO Token 验证服务".into());
    }

    let mut spawned = command.spawn();
    if spawned
        .as_ref()
        .is_err_and(|err| err.kind() == io::ErrorKind::ExecutableFileBusy)
    {
        sleep(POLL).await;
        spawned = command.spawn();
    }
    let mut child = Invocation::new(spawned.map_err(|err| match err.kind() {
        io::ErrorKind::NotFound => "PO Token 验证服务启动失败：找不到 ytd 命令".to_owned(),
        io::ErrorKind::PermissionDenied => {
            "PO Token 验证服务启动失败：没有执行 ytd 的权限".to_owned()
        }
        _ => format!("PO Token 验证服务启动失败：{err}"),
    })?);

    let deadline = Instant::now() + timeout;
    loop {
        if manager.is_exiting() {
            return Err("应用正在退出，已取消启动 PO Token 验证服务".into());
        }
        if let Some(url) = parse_ready_url(&ready_path) {
            return Ok(RunningServer {
                url,
                child,
                _dir: dir,
            });
        }
        if let Some(status) = child
            .try_wait()
            .map_err(|err| format!("PO Token 验证服务状态异常：{err}"))?
        {
            let detail = read_cli_error(&mut stdout_file)
                .or_else(|| read_stderr_tail(&stderr_path))
                .unwrap_or_else(|| format!("进程提前退出（{status}）"));
            return Err(format!("PO Token 验证服务启动失败：{detail}"));
        }
        if Instant::now() >= deadline {
            return Err("PO Token 验证服务启动超时，请检查 Node.js 环境或网络连接".into());
        }
        sleep(POLL).await;
    }
}
