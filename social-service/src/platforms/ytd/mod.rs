use serde::{de::DeserializeOwned, Deserialize};
use std::{
    fs::{self, DirBuilder, File},
    io::{self, BufReader, Seek},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{Arc, Condvar, LazyLock, Mutex},
    time::Duration,
};
use tokio::{
    sync::{watch, Semaphore},
    time::{sleep, Instant},
};
use Error::{Cancelled, InvalidResponse, TemporaryFiles};

#[cfg(test)]
#[cfg(unix)]
mod maintenance_tests;
#[cfg(test)]
mod tests;

const EXIT_WAIT: Duration = Duration::from_secs(5);
pub const POLL: Duration = Duration::from_millis(20);

#[derive(Default)]
struct InvocationState {
    active: usize,
    readers: usize,
    updating: bool,
}

pub struct Invocations {
    active: Mutex<InvocationState>,
    finished: Condvar,
    exiting: watch::Sender<bool>,
}

impl Default for Invocations {
    fn default() -> Self {
        Self {
            active: Mutex::default(),
            finished: Condvar::new(),
            exiting: watch::channel(false).0,
        }
    }
}

impl Invocations {
    fn begin(&self) -> Result<ActiveInvocation<'_>, Error> {
        let mut active = self.active.lock().unwrap();
        self.check_exit()?;
        if active.updating {
            return Err(Error::Updating);
        }
        active.active += 1;
        Ok(ActiveInvocation(self, InvocationKind::Business))
    }

    fn begin_update(&self) -> Result<ActiveInvocation<'_>, Error> {
        let mut state = self.active.lock().unwrap();
        self.check_exit()?;
        if state.updating {
            return Err(Error::Busy("已有 ytd 更新正在进行"));
        }
        if state.active > 0 {
            return Err(Error::Busy(
                "当前有视频采集或转写任务正在运行，请等待完成后再更新 ytd",
            ));
        }
        state.updating = true;
        Ok(ActiveInvocation(self, InvocationKind::Update))
    }

    fn begin_read(&self) -> Result<ActiveInvocation<'_>, Error> {
        let mut state = self.active.lock().unwrap();
        self.check_exit()?;
        state.readers += 1;
        Ok(ActiveInvocation(self, InvocationKind::Read))
    }

    fn check_exit(&self) -> Result<(), Error> {
        if *self.exiting.borrow() {
            return Err(Cancelled);
        }
        Ok(())
    }

    pub fn shutdown(&self, wait: Duration) -> bool {
        let active = self.active.lock().unwrap();
        self.exiting.send_replace(true);
        let (active, _) = self
            .finished
            .wait_timeout_while(active, wait, |state| {
                state.active > 0 || state.readers > 0 || state.updating
            })
            .unwrap();
        active.active == 0 && active.readers == 0 && !active.updating
    }
}

enum InvocationKind {
    Business,
    Read,
    Update,
}

struct ActiveInvocation<'a>(&'a Invocations, InvocationKind);

impl Drop for ActiveInvocation<'_> {
    fn drop(&mut self) {
        let mut active = self.0.active.lock().unwrap();
        match self.1 {
            InvocationKind::Business => active.active -= 1,
            InvocationKind::Read => active.readers -= 1,
            InvocationKind::Update => active.updating = false,
        }
        self.0.finished.notify_all();
    }
}

static TRANSCRIPTS: Semaphore = Semaphore::const_new(1);

static INVOCATIONS: LazyLock<Arc<Invocations>> = LazyLock::new(Arc::default);

pub(crate) fn ytd_exit_signal() -> watch::Receiver<bool> {
    INVOCATIONS.exiting.subscribe()
}

pub fn shutdown_ytd_invocations() -> bool {
    INVOCATIONS.shutdown(EXIT_WAIT)
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct YtdPolicy {
    pub provider_url: Option<String>,
    pub cookies: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub enum Error {
    Updating,
    Busy(&'static str),
    Cancelled,
    InvalidResponse,
    TemporaryFiles,
    DependencyUnavailable,
    RequestFailed,
    TranscriptFailed,
    Remote(CliError, bool),
}

pub struct Cli {
    pub executable: PathBuf,
    pub temp_root: PathBuf,
    pub invocations: Arc<Invocations>,
    pub policy: YtdPolicy,
}

impl Default for Cli {
    fn default() -> Self {
        Self::with_policy(YtdPolicy::default())
    }
}

impl Cli {
    pub fn with_policy(policy: YtdPolicy) -> Self {
        Self {
            executable: "ytd".into(),
            temp_root: std::env::temp_dir(),
            invocations: INVOCATIONS.clone(),
            policy,
        }
    }
}

pub struct InvocationDir(PathBuf);

impl InvocationDir {
    pub fn create(root: &Path) -> Result<Self, Error> {
        let root = root.canonicalize().map_err(|_| TemporaryFiles)?;
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| TemporaryFiles)?;
        let path = root.join(format!("social-ytd-{:032x}", u128::from_ne_bytes(random)));
        let mut builder = DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&path).map_err(|_| TemporaryFiles)?;
        Ok(Self(path))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for InvocationDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub struct Invocation(Child);

impl Invocation {
    pub fn new(child: Child) -> Self {
        Self(child)
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.0.try_wait()
    }
}

#[cfg(unix)]
fn signal_group(child: &Child, signal: i32) {
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    // The child was started in a new group; its PID addresses only that group.
    if let Ok(pid) = i32::try_from(child.id()) {
        unsafe { kill(-pid, signal) };
    }
}

impl Drop for Invocation {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(Some(_))) {
            return;
        }
        #[cfg(unix)]
        {
            // ytd's TERM handler stops its own isolated download/transcription subprocesses.
            signal_group(&self.0, 15);
            let end = std::time::Instant::now() + Duration::from_secs(2);
            while std::time::Instant::now() < end {
                if matches!(self.0.try_wait(), Ok(Some(_))) {
                    signal_group(&self.0, 9);
                    return;
                }
                std::thread::sleep(POLL);
            }
            signal_group(&self.0, 9);
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Deserialize)]
pub struct Envelope<T> {
    pub ok: bool,
    pub data: Option<T>,
    pub error: Option<CliError>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct CliError {
    pub code: String,
    pub detail: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct YtdVersionInfo {
    pub version: String,
    pub revision: u32,
    pub api_version: u32,
    pub distribution: String,
}

#[derive(Debug, Deserialize)]
pub struct YtdUpdateOutput {
    pub distribution: Option<String>,
    pub current: Option<String>,
    pub current_revision: Option<u32>,
    pub latest: Option<String>,
    pub latest_revision: Option<u32>,
    pub available: Option<bool>,
    pub updated: Option<bool>,
    pub message: Option<String>,
}

pub enum Operation<'a> {
    List { url: &'a str, limit: usize },
    Channel(&'a str),
    Info(&'a str),
    Transcript(&'a str, bool),
}

// ytd's transcript-only command commits audio.<ext> in its private task directory
// before starting local Whisper. Partial files (e.g. audio.m4a.part) do not count.
// This marker is optional: an unknown ytd layout falls back to process completion.
fn finalized_audio(root: &Path) -> bool {
    fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .any(|task| {
            (task
                .file_name()
                .to_string_lossy()
                .starts_with("youtube-transcript-v1-")
                || task
                    .file_name()
                    .to_string_lossy()
                    .starts_with("bilibili-transcript-v1-"))
                && task.file_type().is_ok_and(|kind| kind.is_dir())
                && fs::read_dir(task.path())
                    .into_iter()
                    .flatten()
                    .flatten()
                    .any(|file| {
                        let name = file.file_name();
                        name.to_str()
                            .and_then(|name| name.strip_prefix("audio."))
                            .is_some_and(|ext| {
                                !ext.is_empty()
                                    && ext.bytes().all(|b| b.is_ascii_alphanumeric())
                                    && !matches!(ext, "part" | "ytdl" | "tmp")
                            })
                            && file.file_type().is_ok_and(|kind| kind.is_file())
                            && file.metadata().is_ok_and(|metadata| metadata.len() > 0)
                    })
        })
}

impl Cli {
    pub async fn version(&self) -> Result<YtdVersionInfo, Error> {
        let _read = self.invocations.begin_read()?;
        self.maintenance(&["version"]).await
    }

    pub async fn check_update(&self) -> Result<YtdUpdateOutput, Error> {
        let _read = self.invocations.begin_read()?;
        self.maintenance(&["update", "--check"]).await
    }

    pub async fn run_update(&self) -> Result<YtdUpdateOutput, Error> {
        let _update = self.invocations.begin_update()?;
        self.maintenance(&["update", "--yes"]).await
    }

    // Maintenance inherits the desktop session environment unchanged. In particular,
    // neither collection cookies, PO token policy nor the transcript permit apply.
    async fn maintenance<T: DeserializeOwned>(&self, args: &[&str]) -> Result<T, Error> {
        self.invocations.check_exit()?;
        let dir = InvocationDir::create(&self.temp_root)?;
        let mut output = File::options()
            .create_new(true)
            .read(true)
            .write(true)
            .open(dir.path().join("stdout.json"))
            .map_err(|_| TemporaryFiles)?;
        let mut command = Command::new(&self.executable);
        command
            .args(args)
            .arg("--json")
            .stdin(Stdio::null())
            .stdout(output.try_clone().map_err(|_| TemporaryFiles)?)
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        self.invocations.check_exit()?;
        let mut child = Invocation(command.spawn().map_err(|err| match err.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied => {
                Error::DependencyUnavailable
            }
            _ => Error::RequestFailed,
        })?);
        let status = loop {
            self.invocations.check_exit()?;
            if let Some(status) = child.try_wait().map_err(|_| Error::RequestFailed)? {
                break status;
            }
            sleep(POLL).await;
        };
        output.rewind().map_err(|_| InvalidResponse)?;
        let result: Envelope<T> =
            serde_json::from_reader(BufReader::new(output)).map_err(|_| InvalidResponse)?;
        match (status.success(), result.ok, result.data, result.error) {
            (true, true, Some(data), None) => Ok(data),
            (false, false, None, Some(error)) => Err(Error::Remote(error, false)),
            _ => Err(InvalidResponse),
        }
    }

    pub async fn invoke<T: DeserializeOwned>(&self, operation: Operation<'_>) -> Result<T, Error> {
        self.invoke_with_audio_marker(operation, &mut None).await
    }

    pub async fn invoke_with_audio_marker<T: DeserializeOwned>(
        &self,
        operation: Operation<'_>,
        audio_finished: &mut Option<Instant>,
    ) -> Result<T, Error> {
        let track_audio = matches!(operation, Operation::Transcript(..));
        // Keep the invocation registered until both its child and its directory have been dropped.
        let _active = self.invocations.begin()?;
        let _transcription = if track_audio {
            let mut exiting = self.invocations.exiting.subscribe();
            if *exiting.borrow() {
                return Err(Cancelled);
            }
            Some(tokio::select! {
                permit = TRANSCRIPTS.acquire() => permit.map_err(|_| Cancelled)?,
                _ = exiting.changed() => return Err(Cancelled),
            })
        } else {
            None
        };
        self.invocations.check_exit()?;
        let dir = InvocationDir::create(&self.temp_root)?;
        let output_path = dir.0.join("stdout.json");
        let mut output = File::options()
            .create_new(true)
            .write(true)
            .read(true)
            .open(&output_path)
            .map_err(|_| TemporaryFiles)?;
        let mut command = Command::new(&self.executable);
        let fallback = match operation {
            Operation::List { url, limit } => {
                command.args(["list", url, "--limit", &limit.to_string()]);
                Error::RequestFailed
            }
            Operation::Channel(url) => {
                command.args(["channel", url]);
                Error::RequestFailed
            }
            Operation::Info(url) => {
                command.args(["info", url]);
                Error::RequestFailed
            }
            Operation::Transcript(url, use_gpu) => {
                command
                    .args(["download", url, "--transcript-only", "-o"])
                    .arg(&dir.0)
                    .arg(if use_gpu { "--gpu" } else { "--cpu" });
                Error::TranscriptFailed
            }
        };
        if let Some(path) = &self.policy.cookies {
            command.arg("--cookies").arg(path);
        }
        command
            .arg("--json")
            .env("TMPDIR", &dir.0)
            .env("TEMP", &dir.0)
            .env("TMP", &dir.0)
            .stdin(Stdio::null())
            .stdout(output.try_clone().map_err(|_| TemporaryFiles)?)
            .stderr(Stdio::null());
        match &self.policy.provider_url {
            None => {
                command
                    .env("PO_TOKEN_ENABLED", "false")
                    .env_remove("PO_TOKEN_PROVIDER_URL");
            }
            Some(url) => {
                command
                    .env("PO_TOKEN_ENABLED", "true")
                    .env("PO_TOKEN_PROVIDER_URL", url);
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        self.invocations.check_exit()?;
        let mut spawned = command.spawn();
        if spawned
            .as_ref()
            .is_err_and(|err| err.kind() == io::ErrorKind::ExecutableFileBusy)
        {
            sleep(POLL).await;
            self.invocations.check_exit()?;
            spawned = command.spawn();
        }
        let mut child = Invocation(spawned.map_err(|err| match err.kind() {
            io::ErrorKind::NotFound
            | io::ErrorKind::PermissionDenied
            | io::ErrorKind::ExecutableFileBusy => Error::DependencyUnavailable,
            _ => fallback.clone(),
        })?);
        let mut next_audio_check = Instant::now();
        let status = loop {
            self.invocations.check_exit()?;
            if let Some(status) = child.0.try_wait().map_err(|_| fallback.clone())? {
                break status;
            }
            if track_audio && audio_finished.is_none() && Instant::now() >= next_audio_check {
                if finalized_audio(dir.path()) {
                    *audio_finished = Some(Instant::now());
                }
                next_audio_check = Instant::now() + Duration::from_millis(250);
            }
            sleep(POLL).await;
        };
        output.rewind().map_err(|_| InvalidResponse)?;
        let result: Envelope<T> =
            serde_json::from_reader(BufReader::new(output)).map_err(|_| InvalidResponse)?;
        match (status.success(), result.ok, result.data, result.error) {
            (true, true, Some(data), None) => Ok(data),
            (false, false, None, Some(error)) => Err(Error::Remote(error, track_audio)),
            _ => Err(InvalidResponse),
        }
    }
}
