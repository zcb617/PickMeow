//! Desktop-only bridge to `ytd download-x`. No browser transfer or vendored scripts.
#[cfg(test)]
mod tests;

use serde::Deserialize;
use std::{
    borrow::Cow,
    fs::{self, DirBuilder, File, OpenOptions},
    io::{Read, Seek},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};
use tokio::time::{sleep, timeout_at, Instant};
use url::Url;

#[cfg(test)]
use std::sync::Mutex;

#[cfg(test)]
static TEST_EXECUTABLE: Mutex<Option<PathBuf>> = Mutex::new(None);

#[cfg(test)]
pub(crate) fn set_test_executable(executable: Option<PathBuf>) {
    *TEST_EXECUTABLE.lock().unwrap() = executable;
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
            Self::Unavailable => "未检测到视频采集引擎 ytd，请先安装后重试",
            Self::Blocked => "访问受限",
            Self::Size { bytes, limit } => {
                let limit = *limit as f64 / (1024.0 * 1024.0);
                return match bytes {
                    Some(bytes) => {
                        let size = *bytes as f64 / (1024.0 * 1024.0);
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

// Every subprocess (including any downloader descendants) runs in its own
// process group. Dropping either timeout/cancellation future reaps it.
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

#[derive(Deserialize)]
struct Envelope {
    ok: bool,
    data: Option<DownloadData>,
    error: Option<CliError>,
}

#[derive(Deserialize)]
struct DownloadData {
    video_path: PathBuf,
}

#[derive(Deserialize)]
struct CliError {
    detail: Option<String>,
    message: Option<String>,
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
    #[cfg(test)]
    let executable = TEST_EXECUTABLE
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_else(|| PathBuf::from("ytd"));
    #[cfg(not(test))]
    let executable = PathBuf::from("ytd");
    download_from(&executable, src, data, folder, stem, max, article_end).await
}

async fn download_from(
    executable: &Path,
    src: &str,
    data: &Path,
    folder: &Path,
    stem: &str,
    max: u64,
    article_end: Instant,
) -> Result<String, Failure> {
    let src = valid_url(src).ok_or(Failure::Type)?;
    if Instant::now() >= article_end {
        return Err(Failure::ArticleTimeout);
    }
    let result = download_with(executable, &src, data, folder, stem, max, article_end).await;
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
        // Keep stdout only as an open descriptor so it never remains in the download folder.
        fs::remove_file(path)?;
        Ok(fd)
    }
}

impl Drop for DownloadScratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn map_error(error: CliError, max: u64) -> Failure {
    if let Some(detail) = error.detail.as_deref() {
        match detail {
            "blocked" => return Failure::Blocked,
            "size" => {
                return Failure::Size {
                    bytes: None,
                    limit: max,
                }
            }
            "timeout" => return Failure::Timeout,
            "type" | "source" => return Failure::Type,
            "incomplete" => return Failure::Incomplete,
            _ => {}
        }
    }
    let message = error.message.as_deref().unwrap_or_default();
    if message.contains("拒绝") || message.contains("限制下载") {
        Failure::Blocked
    } else if message.contains("大小上限") || message.contains("--max-bytes") {
        Failure::Size {
            bytes: None,
            limit: max,
        }
    } else if message.contains("超时") {
        Failure::Timeout
    } else if message.contains("文件类型") || message.contains("video.twimg.com") {
        Failure::Type
    } else if message.contains("不完整") || message.contains("为空") {
        Failure::Incomplete
    } else {
        Failure::Request
    }
}

async fn download_with(
    executable: &Path,
    src: &Url,
    #[allow(unused_variables)] data: &Path,
    folder: &Path,
    stem: &str,
    max: u64,
    end: Instant,
) -> Result<String, Failure> {
    let scratch = DownloadScratch::create(folder).map_err(|_| Failure::Request)?;
    let directory = &scratch.0;
    let mut output = scratch.stream("stdout").map_err(|_| Failure::Request)?;
    let stdout = output.try_clone().map_err(|_| Failure::Request)?;
    let mut command = Command::new(executable);
    command
        .args(["download-x", src.as_str(), "-o"])
        .arg(directory)
        .args(["--max-bytes", &max.to_string(), "--json"])
        .current_dir(directory)
        .stdin(Stdio::null())
        .stdout(stdout);
    #[cfg(test)]
    command.env("SOCIAL_TEST_VIDEO_DATA", data);
    let success = run(&mut command, end).await.map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied => Failure::Unavailable,
        std::io::ErrorKind::TimedOut => Failure::Timeout,
        _ => Failure::Request,
    })?;
    output.rewind().map_err(|_| Failure::Request)?;
    let report: Envelope =
        serde_json::from_reader(output.take(16384)).map_err(|_| Failure::Request)?;
    let path = match (success, report.ok, report.data, report.error) {
        (true, true, Some(data), None) => data.video_path,
        (false, false, None, Some(error)) => return Err(map_error(error, max)),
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
