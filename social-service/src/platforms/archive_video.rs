use crate::models::archive::VideoFormat;
use std::{
    fs::File,
    io::{self, Read, Seek},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    thread,
    time::{Duration, Instant},
};

const POSTER_TIMEOUT: Duration = Duration::from_secs(4);
const PROBE_TIMEOUT: Duration = Duration::from_secs(4);
const FRAME_TIMEOUT: Duration = Duration::from_secs(6);
const BATCH_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_POSTER_BYTES: u64 = 512 * 1024;
const MAX_PROBE_BYTES: u64 = 64 * 1024;
const MAX_FRAME_BYTES: u64 = 1024 * 1024;
const MAX_PIXELS: &str = "16777216";
static POSTER_JOB: Mutex<()> = Mutex::new(());
static EXTERNAL_VIDEO_JOB: Mutex<()> = Mutex::new(());

pub(crate) struct VideoProbe {
    pub duration_seconds: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub has_audio: bool,
}

pub(crate) struct ExtractedVideoFrames {
    pub probe: VideoProbe,
    pub frames: Vec<(f64, Vec<u8>)>,
}

pub(crate) enum VideoToolError {
    MissingBinary(&'static str),
    Busy(&'static str),
    Cancelled(&'static str),
    DecodeFailed(&'static str),
}

fn local_input_args(command: &mut Command, format: VideoFormat, len: u64) -> &mut Command {
    command.args(["-protocol_whitelist", "file,subfile"]);
    match format {
        VideoFormat::Mp4 => {
            command.args(["-f", "mov", "-enable_drefs", "0", "-use_absolute_path", "0"])
        }
        VideoFormat::Webm => command.args(["-f", "matroska"]),
    };
    // Preserve seeking on the verified descriptor; never read beyond the
    // validated length, even if another process appends to the file.
    command
        .arg("-i")
        .arg(format!("subfile,,start,0,end,{len},,:/proc/self/fd/0"))
        .stderr(Stdio::null())
}

fn local_input(command: &mut Command, format: VideoFormat, len: u64) -> &mut Command {
    command.args(["-max_pixels", MAX_PIXELS]);
    local_input_args(command, format, len)
}

fn run_bounded(
    command: &mut Command,
    file: File,
    timeout: Duration,
    max_bytes: u64,
    cancel: Option<&AtomicBool>,
) -> io::Result<Vec<u8>> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let mut child = command.stdin(file).stdout(Stdio::piped()).spawn()?;
    let start = Instant::now();
    let mut pipe = child
        .stdout
        .take()
        .expect("piped stdout")
        .take(max_bytes + 1);
    thread::scope(|scope| {
        let reader = scope.spawn(move || {
            let mut bytes = Vec::new();
            pipe.read_to_end(&mut bytes)?;
            Ok::<_, io::Error>(bytes)
        });
        let status = loop {
            if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                break Err(io::ErrorKind::Interrupted.into());
            }
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if start.elapsed() < timeout => thread::sleep(Duration::from_millis(10)),
                Ok(None) => break Err(io::ErrorKind::TimedOut.into()),
                Err(err) => break Err(err),
            }
        };
        if status.is_err() {
            let _ = child.kill();
            let _ = child.wait();
        }
        status.and_then(|status| {
            let bytes = reader.join().map_err(|_| io::ErrorKind::Other)??;
            if status.success() && bytes.len() as u64 <= max_bytes {
                Ok(bytes)
            } else {
                Err(io::ErrorKind::InvalidData.into())
            }
        })
    })
}

fn decode_poster(file: File, format: VideoFormat, len: u64) -> io::Result<Vec<u8>> {
    if file.metadata()?.len() != len {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut command = Command::new("/usr/bin/ffmpeg");
    command.args([
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-max_alloc",
        "67108864",
        "-threads",
        "1",
    ]);
    local_input(&mut command, format, len).args([
        "-map",
        "0:V:0",
        "-frames:v",
        "1",
        "-filter_threads",
        "1",
        "-vf",
        "scale=min(640\\,iw):min(360\\,ih):force_original_aspect_ratio=decrease",
        "-c:v",
        "mjpeg",
        "-threads",
        "1",
        "-f",
        "image2pipe",
        "pipe:1",
    ]);
    let bytes = run_bounded(&mut command, file, POSTER_TIMEOUT, MAX_POSTER_BYTES, None)?;
    if bytes.starts_with(b"\xff\xd8\xff") && bytes.ends_with(b"\xff\xd9") {
        Ok(bytes)
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

fn parse_duration(value: &serde_json::Value) -> Option<f64> {
    value
        .as_str()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d >= 0.0)
}

fn probe_inner(
    file: File,
    format: VideoFormat,
    len: u64,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<VideoProbe, VideoToolError> {
    if file
        .metadata()
        .map_err(|_| VideoToolError::DecodeFailed("无法读取本地视频"))?
        .len()
        != len
    {
        return Err(VideoToolError::DecodeFailed("视频文件已变化或不可读取"));
    }
    let mut command = Command::new("/usr/bin/ffprobe");
    command.args(["-hide_banner", "-v", "error", "-max_alloc", "67108864"]);
    local_input_args(&mut command, format, len).args([
        "-show_entries",
        "format=duration:stream=codec_type,width,height,duration:stream_disposition=attached_pic",
        "-of",
        "json",
    ]);
    let bytes = run_bounded(&mut command, file, timeout, MAX_PROBE_BYTES, cancel).map_err(
        |err| match err.kind() {
            io::ErrorKind::NotFound => {
                VideoToolError::MissingBinary("当前环境未安装 FFprobe，无法读取视频元信息")
            }
            io::ErrorKind::Interrupted => VideoToolError::Cancelled("请求已取消"),
            _ => VideoToolError::DecodeFailed("无法解析该视频的元信息"),
        },
    )?;
    let json: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|_| VideoToolError::DecodeFailed("无法解析该视频的元信息"))?;
    let container_duration = parse_duration(&json["format"]["duration"]);
    let mut found_video_stream = false;
    let mut stream_duration = None;
    let mut width = None;
    let mut height = None;
    let mut has_audio = false;
    if let Some(streams) = json["streams"].as_array() {
        for stream in streams {
            match stream["codec_type"].as_str() {
                Some("video")
                    if !found_video_stream
                        && stream["disposition"]["attached_pic"].as_i64() != Some(1) =>
                {
                    found_video_stream = true;
                    stream_duration = parse_duration(&stream["duration"]);
                    width = stream["width"]
                        .as_u64()
                        .and_then(|v| u32::try_from(v).ok())
                        .filter(|&v| v > 0);
                    height = stream["height"]
                        .as_u64()
                        .and_then(|v| u32::try_from(v).ok())
                        .filter(|&v| v > 0);
                }
                Some("audio") => has_audio = true,
                _ => {}
            }
        }
    }
    if !found_video_stream {
        return Err(VideoToolError::DecodeFailed("视频文件不含可解码的视频轨道"));
    }
    Ok(VideoProbe {
        duration_seconds: stream_duration.or(container_duration),
        width,
        height,
        has_audio,
    })
}

fn extract_frame_once(
    file: File,
    format: VideoFormat,
    len: u64,
    seek_seconds: f64,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<Option<Vec<u8>>, VideoToolError> {
    if file
        .metadata()
        .map_err(|_| VideoToolError::DecodeFailed("无法读取本地视频"))?
        .len()
        != len
    {
        return Err(VideoToolError::DecodeFailed("视频文件已变化或不可读取"));
    }
    let mut command = Command::new("/usr/bin/ffmpeg");
    command.args([
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-max_alloc",
        "67108864",
        "-threads",
        "1",
    ]);
    if seek_seconds > 0.0 {
        command.args(["-ss", &format!("{seek_seconds:.3}")]);
    }
    local_input(&mut command, format, len).args([
        "-map",
        "0:V:0",
        "-frames:v",
        "1",
        "-filter_threads",
        "1",
        "-vf",
        "scale=min(1280\\,iw):min(720\\,ih):force_original_aspect_ratio=decrease",
        "-q:v",
        "4",
        "-c:v",
        "mjpeg",
        "-threads",
        "1",
        "-f",
        "image2pipe",
        "pipe:1",
    ]);
    let bytes = run_bounded(&mut command, file, timeout, MAX_FRAME_BYTES, cancel).map_err(
        |err| match err.kind() {
            io::ErrorKind::NotFound => {
                VideoToolError::MissingBinary("当前环境未安装 FFmpeg，无法提取视频帧")
            }
            io::ErrorKind::Interrupted => VideoToolError::Cancelled("请求已取消"),
            _ => VideoToolError::DecodeFailed("无法在指定时间点解码视频帧"),
        },
    )?;
    if bytes.is_empty() {
        return Ok(None);
    }
    if bytes.starts_with(b"\xff\xd8\xff") && bytes.ends_with(b"\xff\xd9") {
        Ok(Some(bytes))
    } else {
        Err(VideoToolError::DecodeFailed("无法在指定时间点解码视频帧"))
    }
}

fn fallback_seeks(target: f64) -> Vec<f64> {
    let mut candidates = vec![target];
    if target > 0.0 {
        for next in [
            (target - 0.04).max(0.0),
            (target - 0.08).max(0.0),
            (target - 0.15).max(0.0),
            (target - 0.30).max(0.0),
            (target - 0.60).max(0.0),
            (target * 0.5).max(0.0),
            0.0,
        ] {
            let rounded = (next * 100.0).round() / 100.0;
            if candidates
                .last()
                .is_none_or(|&prev| (prev - rounded).abs() >= 0.01)
            {
                candidates.push(rounded);
            }
        }
    }
    candidates
}

pub(crate) fn probe(
    file: File,
    format: VideoFormat,
    len: u64,
    cancel: &AtomicBool,
) -> Result<VideoProbe, VideoToolError> {
    let _job = EXTERNAL_VIDEO_JOB
        .try_lock()
        .map_err(|_| VideoToolError::Busy("视频处理繁忙，请稍后重试"))?;
    probe_inner(file, format, len, PROBE_TIMEOUT, Some(cancel))
}

pub(crate) fn probe_and_extract_frames<E>(
    mut file: File,
    format: VideoFormat,
    len: u64,
    cancel: &AtomicBool,
    plan: impl FnOnce(&VideoProbe) -> Result<Vec<f64>, E>,
    on_tool_err: impl Fn(VideoToolError) -> E,
) -> Result<ExtractedVideoFrames, E> {
    let _job = EXTERNAL_VIDEO_JOB
        .try_lock()
        .map_err(|_| on_tool_err(VideoToolError::Busy("视频处理繁忙，请稍后重试")))?;
    let deadline = Instant::now() + BATCH_TIMEOUT;
    let remaining = || -> Result<Duration, E> {
        if cancel.load(Ordering::Relaxed) {
            return Err(on_tool_err(VideoToolError::Cancelled("请求已取消")));
        }
        deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| on_tool_err(VideoToolError::DecodeFailed("提取视频帧超时")))
    };
    let probe_file = file
        .try_clone()
        .map_err(|_| on_tool_err(VideoToolError::DecodeFailed("无法读取本地视频")))?;
    let probe_timeout = remaining()?.min(PROBE_TIMEOUT);
    let probe =
        probe_inner(probe_file, format, len, probe_timeout, Some(cancel)).map_err(&on_tool_err)?;
    let schedule = plan(&probe)?;
    let mut frames = Vec::with_capacity(schedule.len());
    for target in schedule {
        let mut decoded = None;
        for seek_ts in fallback_seeks(target) {
            let timeout = remaining()?.min(FRAME_TIMEOUT);
            file.rewind()
                .map_err(|_| on_tool_err(VideoToolError::DecodeFailed("无法读取本地视频")))?;
            let frame_file = file
                .try_clone()
                .map_err(|_| on_tool_err(VideoToolError::DecodeFailed("无法读取本地视频")))?;
            if let Some(bytes) =
                extract_frame_once(frame_file, format, len, seek_ts, timeout, Some(cancel))
                    .map_err(&on_tool_err)?
            {
                decoded = Some((seek_ts, bytes));
                break;
            }
        }
        let Some((actual_ts, bytes)) = decoded else {
            return Err(on_tool_err(VideoToolError::DecodeFailed(
                "无法在指定时间点解码视频帧",
            )));
        };
        frames.push((actual_ts, bytes));
    }
    Ok(ExtractedVideoFrames { probe, frames })
}

pub(crate) fn poster(file: File, format: VideoFormat, len: u64) -> Vec<u8> {
    let Ok(_job) = POSTER_JOB.lock() else {
        return Vec::new();
    };
    decode_poster(file, format, len).unwrap_or_default()
}

pub(crate) fn open(file: File, format: VideoFormat, len: u64) -> Result<(), &'static str> {
    // A container signature alone does not prove that there is a video track.
    // Only hand a file with a decodable video frame (not cover art) to ffplay.
    let _job = POSTER_JOB.lock().map_err(|_| "无法校验本地视频")?;
    let check = file.try_clone().map_err(|_| "无法校验本地视频")?;
    decode_poster(check, format, len)
        .map_err(|_| "外部播放器无法读取此文件，请确认本机有 FFmpeg 且文件有可解码的视频轨道")?;
    let mut command = Command::new("/usr/bin/ffplay");
    command.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-autoexit",
        "-window_title",
        "归档视频",
        "-vst",
        "V:0",
    ]);
    let mut child = local_input(&mut command, format, len)
        .stdin(file)
        .stdout(Stdio::null())
        .spawn()
        .map_err(|_| "无法启动外部播放器，请确认本机已安装 FFmpeg（ffplay）")?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
