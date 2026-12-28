use super::{parse::safe_path, store::article_dir};
use crate::models::{archive::VideoFormat, ImportResult};
use rusqlite::{params, Connection};
use std::{
    fs::File,
    io::{Read, Seek},
    path::{Path, PathBuf},
};

const HEADER_BYTES: usize = 8192;
const UNAVAILABLE: &str = "找不到对应的本地视频，或视频不可读取";
const EMPTY: &str = "视频为空";
const FORMAT: &str = "视频格式不支持或文件已损坏（仅支持 MP4、WebM）";

pub struct VideoFile {
    file: File,
    format: VideoFormat,
    header: Vec<u8>,
    len: u64,
}

impl VideoFile {
    pub fn header(&self) -> &[u8] {
        &self.header
    }

    pub fn expected_mime(&self) -> &'static str {
        self.format.mime_type()
    }

    pub fn byte_len(&self) -> u64 {
        self.len
    }

    pub fn read_exact_at(&mut self, offset: u64, bytes: &mut [u8]) -> std::io::Result<()> {
        self.file.seek(std::io::SeekFrom::Start(offset))?;
        self.file.read_exact(bytes)
    }

    #[cfg(target_os = "linux")]
    pub fn into_input(self) -> (File, VideoFormat, u64) {
        (self.file, self.format, self.len)
    }
}

pub fn video_file_exists(root: &str, folder: &str, file: &str) -> bool {
    video_path(root, folder, file)
        .and_then(|path| Ok(path.symlink_metadata()?))
        .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

pub(super) fn probe_video_header(
    root: &str,
    folder: &str,
    file: &str,
) -> Option<(VideoFormat, Vec<u8>)> {
    let path = video_path(root, folder, file).ok()?;
    let format = video_format(&path)?;
    let mut handle = open_regular(&path).ok()?;
    let len = handle.metadata().ok()?.len();
    if len == 0 {
        return None;
    }
    let mut header = vec![0; len.min(HEADER_BYTES as u64) as usize];
    handle.read_exact(&mut header).ok()?;
    Some((format, header))
}

fn video_format(path: &Path) -> Option<VideoFormat> {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("mp4") => Some(VideoFormat::Mp4),
        Some(ext) if ext.eq_ignore_ascii_case("webm") => Some(VideoFormat::Webm),
        _ => None,
    }
}

pub(super) fn open_path(root: &str, folder: &str, file: &str) -> ImportResult<VideoFile> {
    let path = video_path(root, folder, file)?;
    let format = video_format(&path).ok_or(FORMAT)?;
    let mut file = open_regular(&path).map_err(|_| UNAVAILABLE)?;
    let len = file.metadata().map_err(|_| UNAVAILABLE)?.len();
    if len == 0 {
        return Err(EMPTY.into());
    }
    let mut header = vec![0; len.min(HEADER_BYTES as u64) as usize];
    file.read_exact(&mut header).map_err(|_| UNAVAILABLE)?;
    file.rewind().map_err(|_| UNAVAILABLE)?;
    Ok(VideoFile {
        file,
        format,
        header,
        len,
    })
}

fn video_path(root: &str, folder: &str, file: &str) -> ImportResult<PathBuf> {
    let dir = article_dir(root, folder).map_err(|_| UNAVAILABLE)?;
    safe_path(&dir, file).map_err(|_| UNAVAILABLE.into())
}

pub(super) fn open(
    db: &Connection,
    id: &str,
    version_id: Option<i64>,
    position: i64,
) -> ImportResult<VideoFile> {
    let columns = |r: &rusqlite::Row<'_>| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    };
    let (root, folder, file) = match version_id {
        Some(version_id) => db.query_row(
            "SELECT v.archive_root,v.relative_dir,b.relative_file
             FROM article_versions v JOIN article_version_blocks b USING(version_id)
             WHERE v.article_id=?1 AND v.version_id=?2 AND b.position=?3
               AND b.kind='video' AND b.missing_reason IS NULL",
            params![id, version_id, position],
            columns,
        ),
        None => db.query_row(
            "SELECT archive_root,relative_dir,relative_file FROM articles JOIN blocks USING(article_id)
             WHERE article_id=?1 AND position=?2 AND kind='video' AND missing_reason IS NULL",
            params![id, position],
            columns,
        ),
    }
    .map_err(|_| UNAVAILABLE)?;
    open_path(&root, &folder, &file)
}

#[cfg(target_os = "linux")]
pub(super) fn open_regular(path: &Path) -> std::io::Result<File> {
    use std::{
        fs,
        os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    };
    // O_PATH pins the inode without opening a device or blocking on a FIFO.
    // Check the opened inode's location before opening it for safe reads.
    const O_PATH: i32 = 0o10_000_000;
    let pinned = File::options().read(true).custom_flags(O_PATH).open(path)?;
    let handle = format!("/proc/self/fd/{}", pinned.as_raw_fd());
    if fs::read_link(&handle)? != path || !pinned.metadata()?.is_file() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    File::open(handle)
}

#[cfg(not(target_os = "linux"))]
pub(super) fn open_regular(path: &Path) -> std::io::Result<File> {
    if !path.symlink_metadata()?.is_file() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let file = File::open(path)?;
    if !file.metadata()?.is_file() || path.canonicalize()? != path {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    Ok(file)
}
