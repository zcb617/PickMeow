//! Desktop-only bridge to the bundled video project. No browser transfer.
#[cfg(test)]
mod tests;

use serde::Deserialize;
use serde_json::json;
use std::{
    borrow::Cow,
    fs::{self, DirBuilder, File, OpenOptions},
    io::{Read, Seek},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::OnceLock,
    time::Duration,
};
use tokio::{
    sync::Mutex,
    time::{sleep, timeout_at, Instant},
};
use url::Url;

const INSTALL_TIME: Duration = Duration::from_secs(90);
static PROJECT: OnceLock<PathBuf> = OnceLock::new();
static INSTALL: Mutex<()> = Mutex::const_new(());

pub(crate) fn set_article_video_project(directory: PathBuf) -> Result<(), &'static str> {
    PROJECT
        .set(directory)
        .map_err(|_| "X 长文视频下载项目已配置")
}

pub(super) fn valid_url(src: &str) -> Option<Url> {
    let u = Url::parse(src).ok()?;
    let path = u.path().to_ascii_lowercase();
    (src.len() <= 4096
        && u.scheme() == "https"
        && u.host_str() == Some("video.twimg.com")
        && u.port().is_none()
        && u.username().is_empty()
        && u.password().is_none()
        && u.fragment().is_none()
        && (path.ends_with(".mp4") || path.ends_with(".webm")))
    .then_some(u)
}

pub(crate) fn archive_url(src: &str) -> Option<String> {
    let (_, rest) = src.split_once("://")?;
    let (authority, _) = rest.split_once('/')?;
    if authority.is_empty()
        || authority.contains('@')
        || src
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control() || b == b'\\')
    {
        return None;
    }
    let mut u = valid_url(src)?;
    // Keep an origin reference but never persist signed URLs or query credentials.
    u.set_query(None);
    Some(u.into())
}

#[derive(Debug)]
pub(super) enum Failure {
    Unavailable,
    Setup,
    Blocked,
    Size { bytes: Option<u64>, limit: u64 },
    Timeout,
    ArticleTimeout,
    Type,
    Incomplete,
    Request,
}

impl Failure {
    pub(super) fn message(&self) -> Cow<'static, str> {
        match self {
            Self::Unavailable => "未找到 X 长文视频下载项目，请检查安装后重试",
            Self::Setup => {
                "初始化视频下载环境失败，请检查 Python 3、python3-venv、网络和磁盘权限后重试"
            }
            Self::Blocked => "访问受限",
            Self::Size { bytes, limit } => {
                const MIB: f64 = 1024.0 * 1024.0;
                let limit = *limit as f64 / MIB;
                return match bytes {
                    Some(bytes) => {
                        let size = *bytes as f64 / MIB;
                        // Keep a small overage distinguishable from the whole-MiB limit.
                        let precision = if size - limit < 0.05 { 6 } else { 1 };
                        format!("视频大小 {size:.precision$} MiB，超过同步上限 {limit} MiB")
                    }
                    None => format!("视频超过同步上限 {limit} MiB"),
                }
                .into();
            }
            Self::Timeout => "下载超时（连续 20 秒未收到数据）",
            Self::ArticleTimeout => "长文媒体任务耗尽整篇时限",
            Self::Type => "媒体地址或文件类型不支持",
            Self::Incomplete => "媒体内容不完整",
            Self::Request => "视频下载失败，请检查网络后重试",
        }
        .into()
    }
}

// Every subprocess (including venv/pip and any downloader descendants) runs in
// its own process group. Dropping either timeout/cancellation future reaps it.
struct ProcessGroup(Child);

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            unsafe extern "C" {
                fn kill(pid: i32, signal: i32) -> i32;
            }
            // SAFETY: the child was started as a new Unix process group, so a
            // negative child PID addresses only that group, not the workstation.
            unsafe { kill(-(self.0.id() as i32), 9) };
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn run(command: &mut Command, end: Instant) -> std::io::Result<bool> {
    #[cfg(unix)]
    use std::os::unix::process::CommandExt;
    #[cfg(unix)]
    command.process_group(0);
    command.stderr(Stdio::null());
    if Instant::now() >= end {
        return Err(std::io::ErrorKind::TimedOut.into());
    }
    let mut child = ProcessGroup(command.spawn()?);
    timeout_at(end, async {
        loop {
            let status = child.0.try_wait()?;
            // Tokio polls the child future before the timeout timer.
            if Instant::now() >= end {
                return Err(std::io::ErrorKind::TimedOut.into());
            }
            if let Some(status) = status {
                return Ok(status.success());
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|_| std::io::ErrorKind::TimedOut)?
}

fn quiet(command: &mut Command) -> &mut Command {
    command.stdin(Stdio::null()).stdout(Stdio::null())
}

struct Venv {
    python: PathBuf,
    path: std::ffi::OsString,
}

impl Venv {
    fn new(root: &Path) -> Result<Self, Failure> {
        let bin = root.join("bin");
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let path = std::env::join_paths(
            std::iter::once(bin.clone()).chain(std::env::split_paths(&inherited)),
        )
        .map_err(|_| Failure::Setup)?;
        Ok(Self {
            python: bin.join("python"),
            path,
        })
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.python);
        command
            .args(["-B", "-E", "-s"])
            .current_dir(self.python.parent().expect("venv/bin"))
            .env("PATH", &self.path)
            .env("PYTHON_DOTENV_DISABLED", "1")
            .env("PIP_REQUIRE_VIRTUALENV", "1")
            .env("PIP_NO_INPUT", "1")
            .env("PIP_CONFIG_FILE", "/dev/null")
            .env_remove("PIP_TARGET")
            .env_remove("PIP_PREFIX")
            .env_remove("PIP_ROOT")
            .env_remove("PIP_USER")
            .env_remove("PYTHONPATH")
            .env_remove("PYTHONHOME");
        command
    }

    async fn ready(&self, end: Instant) -> bool {
        if !self.python.with_file_name("yt-dlp").is_file() {
            return false;
        }
        run(
            quiet(self.command().args([
                "-c",
                "import sys, dotenv, yt_dlp; assert sys.prefix != sys.base_prefix",
            ])),
            end,
        )
        .await
        .unwrap_or(false)
    }

    async fn prepare(data: &Path, script: &Path, end: Instant) -> Result<Self, Failure> {
        let end = end.min(Instant::now() + INSTALL_TIME);
        let _lock = timeout_at(end, INSTALL.lock())
            .await
            .map_err(|_| Failure::Setup)?;
        let root = data.join("x-article-video/venv");
        let venv = Self::new(&root)?;
        if venv.ready(end).await {
            return Ok(venv);
        }
        let creation = run(
            quiet(
                Command::new("python3")
                    .args(["-I", "-B", "-m", "venv"])
                    .arg(&root),
            ),
            end,
        )
        .await
        .unwrap_or(false);
        if !creation
            || !run(
                quiet(
                    venv.command()
                        .args(["-m", "pip", "install", "python-dotenv"]),
                ),
                end,
            )
            .await
            .unwrap_or(false)
            || !run(
                quiet(venv.command().arg(script).arg("--upgrade-ytdlp")),
                end,
            )
            .await
            .unwrap_or(false)
            || !venv.ready(end).await
        {
            return Err(Failure::Setup);
        }
        Ok(venv)
    }
}

#[derive(Deserialize)]
struct Report {
    video_path: Option<PathBuf>,
    error: Option<String>,
    content_length: Option<u64>,
}

fn check_file(path: &Path, directory: &Path, max: u64) -> Result<&'static str, Failure> {
    let metadata = path.symlink_metadata().map_err(|_| Failure::Incomplete)?;
    if !path.is_absolute()
        || !metadata.is_file()
        || path.canonicalize().ok().as_deref().and_then(Path::parent) != Some(directory)
    {
        return Err(Failure::Incomplete);
    }
    let bytes = metadata.len();
    if bytes > max {
        return Err(Failure::Size {
            bytes: Some(bytes),
            limit: max,
        });
    }
    if bytes == 0 {
        return Err(Failure::Incomplete);
    }
    let mut header = [0; 8192];
    let mut file = File::open(path).map_err(|_| Failure::Incomplete)?;
    let length = file.read(&mut header).map_err(|_| Failure::Incomplete)?;
    let extension = match infer::get(&header[..length]).map(|t| t.mime_type()) {
        Some("video/mp4") => "mp4",
        Some("video/webm") => "webm",
        _ => return Err(Failure::Type),
    };
    Ok(extension)
}

pub(super) async fn download(
    src: &str,
    data: &Path,
    folder: &Path,
    stem: &str,
    max: u64,
    article_end: Instant,
) -> Result<String, Failure> {
    download_from(
        PROJECT.get().map(PathBuf::as_path),
        src,
        data,
        folder,
        stem,
        max,
        article_end,
    )
    .await
}

async fn download_from(
    project: Option<&Path>,
    src: &str,
    data: &Path,
    folder: &Path,
    stem: &str,
    max: u64,
    article_end: Instant,
) -> Result<String, Failure> {
    if !cfg!(unix) {
        return Err(Failure::Unavailable);
    }
    let src = valid_url(src).ok_or(Failure::Type)?;
    if Instant::now() >= article_end {
        return Err(Failure::ArticleTimeout);
    }
    let scripts = project.ok_or(Failure::Unavailable)?.join("scripts");
    let installer = scripts.join("download_video.py");
    let module = scripts.join("x_workspace_download.py");
    if !installer.is_file() || !module.is_file() {
        return Err(Failure::Unavailable);
    }
    let prepared = Venv::prepare(data, &installer, article_end).await;
    if Instant::now() >= article_end {
        return Err(Failure::ArticleTimeout);
    }
    let venv = prepared?;
    // The downloader times out idle socket reads after 20s. Only the article
    // deadline limits the total duration of a progressing transfer.
    let result = download_with(&venv, &module, &src, folder, stem, max, article_end).await;
    if Instant::now() >= article_end {
        return Err(Failure::ArticleTimeout);
    }
    result
}

struct DownloadScratch(PathBuf);

impl DownloadScratch {
    fn create(folder: &Path) -> std::io::Result<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::DirBuilderExt;
        // Capture and repair already own a unique staging directory and process
        // its media in sequence. Each invocation gets a freshly created subdirectory.
        let path = folder.canonicalize()?.join(".x-video-download");
        let mut builder = DirBuilder::new();
        #[cfg(unix)]
        builder.mode(0o700);
        builder.create(&path)?;
        Ok(Self(path))
    }

    fn stream(&self, name: &str) -> std::io::Result<File> {
        let path = self.0.join(name);
        let fd = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)?;
        // The request may include a signed URL: keep stdin/stdout only as open descriptors.
        fs::remove_file(path)?;
        Ok(fd)
    }
}

impl Drop for DownloadScratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

async fn download_with(
    venv: &Venv,
    module: &Path,
    src: &Url,
    folder: &Path,
    stem: &str,
    max: u64,
    end: Instant,
) -> Result<String, Failure> {
    let scratch = DownloadScratch::create(folder).map_err(|_| Failure::Request)?;
    let directory = &scratch.0;
    let mut input = scratch.stream("stdin").map_err(|_| Failure::Request)?;
    serde_json::to_writer(
        &mut input,
        &json!({"url":src.as_str(), "directory":directory, "max_bytes":max}),
    )
    .map_err(|_| Failure::Request)?;
    input.rewind().map_err(|_| Failure::Request)?;
    let mut output = scratch.stream("stdout").map_err(|_| Failure::Request)?;
    let stdout = output.try_clone().map_err(|_| Failure::Request)?;
    let success = run(
        venv.command()
            .args(["-I", "-c", include_str!("video_bridge.py")])
            .arg(module)
            .current_dir(directory)
            .stdin(input)
            .stdout(stdout),
        end,
    )
    .await
    .map_err(|e| {
        if e.kind() == std::io::ErrorKind::TimedOut {
            Failure::Timeout
        } else {
            Failure::Request
        }
    })?;
    output.rewind().map_err(|_| Failure::Request)?;
    let report: Report =
        serde_json::from_reader(output.take(16384)).map_err(|_| Failure::Request)?;
    let path = match (success, report.video_path, report.error.as_deref()) {
        (true, Some(path), None) => path,
        (false, None, Some("blocked")) => return Err(Failure::Blocked),
        (false, None, Some("size")) => {
            return Err(Failure::Size {
                bytes: report.content_length.filter(|bytes| *bytes > max),
                limit: max,
            })
        }
        (false, None, Some("timeout")) => return Err(Failure::Timeout),
        (false, None, Some("type")) => return Err(Failure::Type),
        (false, None, Some("incomplete")) => return Err(Failure::Incomplete),
        _ => return Err(Failure::Request),
    };
    let ext = check_file(&path, directory, max)?;
    if Instant::now() >= end {
        return Err(Failure::Timeout);
    }
    let name = format!("{stem}.{ext}");
    fs::rename(path, folder.join(&name)).map_err(|_| Failure::Request)?;
    Ok(name)
}
