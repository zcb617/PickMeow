use crate::models::archive::VideoFormat;
use std::{
    fs::File,
    io::{self, Read},
    process::{Command, Stdio},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

const POSTER_TIMEOUT: Duration = Duration::from_secs(4);
const MAX_POSTER_BYTES: u64 = 512 * 1024;
const MAX_PIXELS: &str = "16777216";
static POSTER_JOB: Mutex<()> = Mutex::new(());

fn local_input(command: &mut Command, format: VideoFormat, len: u64) -> &mut Command {
    command.args([
        "-protocol_whitelist",
        "file,subfile",
        "-max_pixels",
        MAX_PIXELS,
    ]);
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
    let mut child = local_input(&mut command, format, len)
        .args([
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
        ])
        .stdin(file)
        .stdout(Stdio::piped())
        .spawn()?;
    let start = Instant::now();
    let mut pipe = child
        .stdout
        .take()
        .expect("piped stdout")
        .take(MAX_POSTER_BYTES + 1);
    thread::scope(|scope| {
        let reader = scope.spawn(move || {
            let mut bytes = Vec::new();
            pipe.read_to_end(&mut bytes)?;
            Ok::<_, io::Error>(bytes)
        });
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if start.elapsed() < POSTER_TIMEOUT => {
                    thread::sleep(Duration::from_millis(10))
                }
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
            if status.success()
                && bytes.len() as u64 <= MAX_POSTER_BYTES
                && bytes.starts_with(b"\xff\xd8\xff")
                && bytes.ends_with(b"\xff\xd9")
            {
                Ok(bytes)
            } else {
                Err(io::ErrorKind::InvalidData.into())
            }
        })
    })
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
