use super::po_token::{self, YtdPolicy};
use super::YoutubeError;
use super::YoutubeError::{Cancelled, InvalidResponse, TemporaryFiles, TimedOut};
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
    sync::watch,
    time::{sleep, Instant},
};

const EXIT_WAIT: Duration = Duration::from_secs(5);
pub(super) const POLL: Duration = Duration::from_millis(20);

pub(super) struct Invocations {
    active: Mutex<usize>,
    finished: Condvar,
    exiting: watch::Sender<bool>,
}

impl Default for Invocations {
    fn default() -> Self {
        Self {
            active: Mutex::new(0),
            finished: Condvar::new(),
            exiting: watch::channel(false).0,
        }
    }
}

impl Invocations {
    fn begin(&self) -> Result<ActiveInvocation<'_>, YoutubeError> {
        let mut active = self.active.lock().unwrap();
        self.check_exit()?;
        *active += 1;
        Ok(ActiveInvocation(self))
    }

    fn check_exit(&self) -> Result<(), YoutubeError> {
        if *self.exiting.borrow() {
            return Err(Cancelled);
        }
        Ok(())
    }

    pub(super) fn shutdown(&self, wait: Duration) -> bool {
        let active = self.active.lock().unwrap();
        self.exiting.send_replace(true);
        let (active, _) = self
            .finished
            .wait_timeout_while(active, wait, |count| *count > 0)
            .unwrap();
        *active == 0
    }
}

struct ActiveInvocation<'a>(&'a Invocations);

impl Drop for ActiveInvocation<'_> {
    fn drop(&mut self) {
        let mut active = self.0.active.lock().unwrap();
        *active -= 1;
        if *active == 0 {
            self.0.finished.notify_all();
        }
    }
}

static INVOCATIONS: LazyLock<Arc<Invocations>> = LazyLock::new(Arc::default);

pub(crate) fn ytd_exit_signal() -> watch::Receiver<bool> {
    INVOCATIONS.exiting.subscribe()
}

pub fn shutdown_ytd_invocations() -> bool {
    let finished = INVOCATIONS.shutdown(EXIT_WAIT);
    po_token::shutdown();
    finished
}

pub(super) struct Cli {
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
    pub(super) fn with_policy(policy: YtdPolicy) -> Self {
        Self {
            executable: "ytd".into(),
            temp_root: std::env::temp_dir(),
            invocations: INVOCATIONS.clone(),
            policy,
        }
    }
}

pub(super) struct InvocationDir(PathBuf);

impl InvocationDir {
    pub(super) fn create(root: &Path) -> Result<Self, YoutubeError> {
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

    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for InvocationDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) struct Invocation(Child);

impl Invocation {
    pub(super) fn new(child: Child) -> Self {
        Self(child)
    }

    pub(super) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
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
pub(super) struct Envelope<T> {
    pub(super) ok: bool,
    pub(super) data: Option<T>,
    pub(super) error: Option<CliError>,
}

#[derive(Deserialize)]
pub(super) struct CliError {
    pub(super) code: String,
    pub(super) detail: Option<String>,
    pub(super) message: Option<String>,
}

fn restriction(message: &str) -> Option<super::Restriction> {
    use super::Restriction;
    let has = |markers: &[&str]| markers.iter().any(|s| message.contains(s));
    if has(&["http error 429", "http 429"]) {
        Some(Restriction::Http429)
    } else if has(&["too many requests", "rate limit"]) {
        Some(Restriction::RateLimit)
    } else if has(&[
        "verify you are human",
        "confirm you're not a bot",
        "confirm you’re not a bot",
        "人机验证",
    ]) {
        Some(Restriction::HumanVerification)
    } else if has(&["sign in", "login required", "需要登录"]) {
        Some(Restriction::LoginRequired)
    } else if message.contains("平台限制了访问") {
        Some(Restriction::Unknown)
    } else {
        None
    }
}

impl CliError {
    fn reason(&self, fallback: YoutubeError) -> YoutubeError {
        use super::YoutubeError::{
            AccessRestricted, AudioIncomplete, AudioLanguageUnconfirmed, Cancelled,
            DependencyUnavailable, IdentityMismatch, ModelPreparationFailed, ModelUnavailable,
            NoAudioOnly, NotPublished, TranscriptionFailed, TranscriptionIncomplete,
            TranscriptionLanguageMismatch, UnconfirmedVideo, UnsupportedVideo,
        };
        let message = self
            .message
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if message.contains("cookies 文件不存在或不可读") {
            return YoutubeError::CookiesUnavailable;
        }
        match self.detail.as_deref() {
            Some("unsupported_video") => UnsupportedVideo,
            Some("not_published") => NotPublished,
            Some("video_unconfirmed") => UnconfirmedVideo,
            Some("identity_mismatch") => IdentityMismatch,
            Some("cancelled") => Cancelled,
            Some("model_unavailable") => ModelUnavailable,
            Some("model_preparation_failed") => ModelPreparationFailed,
            Some("no_audio_only") => NoAudioOnly,
            Some("audio_language_unconfirmed") => AudioLanguageUnconfirmed,
            Some("audio_duration_unconfirmed" | "audio_incomplete") => AudioIncomplete,
            Some("transcription_failed") => TranscriptionFailed,
            Some("transcription_incomplete") => TranscriptionIncomplete,
            Some("transcription_language_mismatch") => TranscriptionLanguageMismatch,
            Some("dependency_unavailable") => DependencyUnavailable,
            Some(
                "metadata_timeout"
                | "subtitle_timeout"
                | "audio_timeout"
                | "model_preparation_timeout"
                | "transcription_timeout",
            ) => TimedOut,
            Some("metadata_restricted" | "subtitle_restricted" | "audio_restricted") => {
                AccessRestricted(restriction(&message).unwrap_or(super::Restriction::Unknown))
            }
            _ if self.code == "MISSING_DEPENDENCY" => DependencyUnavailable,
            _ if self.code == "CANCELLED" => Cancelled,
            // list/info report the remote diagnostic in message, not in detail.
            _ if self.code == "EXECUTION_FAILED" && self.detail.is_none() => {
                if [
                    "private video",
                    "members-only",
                    "members only",
                    "join this channel to get access",
                    "私人视频",
                    "会员专属",
                ]
                .iter()
                .any(|s| message.contains(s))
                {
                    YoutubeError::PrivateOrMembersOnly
                } else if let Some(reason) = restriction(&message) {
                    AccessRestricted(reason)
                } else {
                    fallback
                }
            }
            _ => fallback,
        }
    }
}

pub(super) enum Operation<'a> {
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
            task.file_name()
                .to_string_lossy()
                .starts_with("youtube-transcript-v1-")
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
    pub(super) async fn invoke<T: DeserializeOwned>(
        &self,
        operation: Operation<'_>,
    ) -> Result<T, YoutubeError> {
        self.invoke_with_audio_marker(operation, &mut None).await
    }

    pub(super) async fn invoke_with_audio_marker<T: DeserializeOwned>(
        &self,
        operation: Operation<'_>,
        audio_finished: &mut Option<Instant>,
    ) -> Result<T, YoutubeError> {
        let track_audio = matches!(operation, Operation::Transcript(..));
        // Keep the invocation registered until both its child and its directory have been dropped.
        let _active = self.invocations.begin()?;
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
                YoutubeError::RequestFailed
            }
            Operation::Channel(url) => {
                command.args(["channel", url]);
                YoutubeError::RequestFailed
            }
            Operation::Info(url) => {
                command.args(["info", url]);
                YoutubeError::RequestFailed
            }
            Operation::Transcript(url, use_gpu) => {
                command
                    .args(["download", url, "--transcript-only", "-o"])
                    .arg(&dir.0)
                    .arg(if use_gpu { "--gpu" } else { "--cpu" });
                YoutubeError::TranscriptFailed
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
            | io::ErrorKind::ExecutableFileBusy => YoutubeError::DependencyUnavailable,
            _ => fallback,
        })?);
        let mut next_audio_check = Instant::now();
        let status = loop {
            self.invocations.check_exit()?;
            if let Some(status) = child.0.try_wait().map_err(|_| fallback)? {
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
            (false, false, None, Some(error)) => Err(error.reason(fallback)),
            _ => Err(InvalidResponse),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_cookies_do_not_expose_the_path() {
        let error = CliError {
            code: "INVALID_ARGUMENT".into(),
            detail: None,
            message: Some("Cookies 文件不存在或不可读：/private/example.txt".into()),
        }
        .reason(YoutubeError::RequestFailed);
        assert_eq!(error, YoutubeError::CookiesUnavailable);
        assert!(!error.to_string().contains("private"));
    }

    #[test]
    fn access_diagnostics_keep_only_the_classified_cause() {
        use crate::models::youtube::Restriction::*;
        for (message, expected) in [
            ("HTTP Error 429: Too Many Requests", Http429),
            ("rate limit exceeded", RateLimit),
            ("Sign in to confirm you’re not a bot", HumanVerification),
            ("Login required", LoginRequired),
            ("平台限制了访问", Unknown),
        ] {
            let error = CliError {
                code: "EXECUTION_FAILED".into(),
                detail: None,
                message: Some(format!("{message} secret")),
            }
            .reason(YoutubeError::RequestFailed);
            assert_eq!(error, YoutubeError::AccessRestricted(expected));
            assert!(!error.to_string().contains("secret"));
        }
    }

    #[test]
    fn only_final_audio_in_the_ytd_task_directory_marks_remote_completion() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let task = root.path().join("youtube-transcript-v1-1-testcase");
        fs::create_dir(&task)?;
        fs::write(root.path().join("audio.m4a"), b"outside the ytd task")?;
        fs::write(task.join("audio.m4a.part"), b"in progress")?;
        assert!(!finalized_audio(root.path()));
        fs::rename(task.join("audio.m4a.part"), task.join("audio.m4a"))?;
        assert!(finalized_audio(root.path()));
        Ok(())
    }
}
