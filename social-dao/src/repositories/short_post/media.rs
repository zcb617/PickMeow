use super::library::payload;
use crate::{
    db,
    models::{short_post::PostMediaSource, ImportResult},
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File, Metadata},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

pub(super) type MediaIndex = BTreeMap<String, String>;

#[derive(Default, Deserialize)]
pub struct LocalMedia {
    #[serde(default)]
    pub(super) local_media: MediaIndex,
}

impl LocalMedia {
    pub(super) fn from_payload(payload: &str) -> Self {
        // A damaged media mapping must not make the post itself unreadable.
        serde_json::from_str(payload).unwrap_or_default()
    }

    pub fn available(&self, data: &Path, id: &str, source: &PostMediaSource) -> bool {
        self.local_media
            .get(&source.url)
            .is_some_and(|name| open_media(data, id, name, source).is_ok())
    }

    pub fn read(&self, data: &Path, id: &str, source: &PostMediaSource) -> Option<Vec<u8>> {
        let name = self.local_media.get(&source.url)?;
        let (file, mut bytes) = open_media(data, id, name, source).ok()?;
        file.take(
            source
                .max_bytes
                .saturating_add(1)
                .checked_sub(bytes.len())? as u64,
        )
        .read_to_end(&mut bytes)
        .ok()?;
        (bytes.len() <= source.max_bytes).then_some(bytes)
    }
}

/// Files are individually published outside SQLite so that only their mapping
/// joins the author transaction. Until that commits, only new files are ours to remove.
pub struct AuthorMedia<'a> {
    data: &'a Path,
    existing: HashMap<String, LocalMedia>,
    added: HashMap<String, MediaIndex>,
    pending: Vec<tempfile::TempPath>,
}

impl<'a> AuthorMedia<'a> {
    pub fn new(data: &'a Path) -> Self {
        Self {
            data,
            existing: HashMap::new(),
            added: HashMap::new(),
            pending: vec![],
        }
    }

    pub fn contains(&mut self, id: &str, source: &PostMediaSource) -> ImportResult<bool> {
        check_id(id)?;
        if !self.existing.contains_key(id) {
            let mapping = payload(&db::open(self.data)?, id)?
                .as_deref()
                .map(LocalMedia::from_payload)
                .unwrap_or_default();
            self.existing.insert(id.into(), mapping);
        }
        Ok(self
            .added
            .get(id)
            .and_then(|index| index.get(&source.url))
            .or_else(|| self.existing.get(id)?.local_media.get(&source.url))
            .is_some_and(|name| open_media(self.data, id, name, source).is_ok()))
    }

    pub fn save(&mut self, id: &str, source: PostMediaSource, bytes: &[u8]) -> ImportResult<()> {
        if bytes.len() > source.max_bytes {
            return Err("短文媒体超限".into());
        }
        let extension = source
            .format
            .extension(bytes)
            .ok_or("短文媒体格式不受支持")?;
        let index = self.added.entry(id.into()).or_default();
        if index.contains_key(&source.url) {
            return Ok(());
        }
        let dir = media_dir(self.data, id, true)?;
        let pending = dir.with_file_name(".pending");
        check_directory(&pending, true)?;
        // A process exit skips Drop. Keep the post ID and the exact published name
        // in an empty marker until the author commit or rollback is complete.
        let marker = tempfile::Builder::new()
            .prefix(&format!("{id}-media-"))
            .suffix(&format!(".{extension}"))
            .tempfile_in(&pending)?
            .into_temp_path();
        let name = marker
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|name| name.split_once('-'))
            .ok_or("短文媒体临时文件名无效")?
            .1
            .to_owned();
        let mut temp = tempfile::Builder::new()
            .prefix(".part-")
            .tempfile_in(&pending)?;
        temp.write_all(bytes)?;
        temp.as_file().sync_all()?;
        temp.persist_noclobber(media_path(self.data, id, &name)?)?;
        self.pending.push(marker);
        index.insert(source.url, name);
        Ok(())
    }

    pub(super) fn added(&self, id: &str) -> Option<&MediaIndex> {
        self.added.get(id).filter(|index| !index.is_empty())
    }

    pub(super) fn commit(mut self) {
        self.added.clear();
    }
}

impl Drop for AuthorMedia<'_> {
    fn drop(&mut self) {
        for (id, index) in &self.added {
            for name in index.values() {
                if let Ok(path) = media_path(self.data, id, name) {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }
}

/// Only called between batches. Never walk unrelated archives or infer ownership
/// from a missing database row alone: only a pending marker authorizes removal.
pub(super) fn recover(data: &Path, db: &rusqlite::Connection) -> ImportResult<()> {
    let mut pending = data.to_path_buf();
    check_directory(&pending, false)?;
    for part in ["采集数据", "X短文", ".pending"] {
        pending.push(part);
        if !pending.try_exists()? {
            return Ok(());
        }
        check_directory(&pending, false)?;
    }
    for entry in fs::read_dir(pending)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let Some(marker) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if marker.starts_with(".part-") {
            fs::remove_file(entry.path())?;
            continue;
        }
        let Some((id, name)) = marker.split_once('-') else {
            continue;
        };
        let Ok(path) = media_path(data, id, name) else {
            continue;
        };
        let local = payload(db, id)?
            .as_deref()
            .map(serde_json::from_str::<LocalMedia>)
            .transpose();
        // A malformed record is not proof that a file can be discarded.
        let Ok(local) = local else {
            continue;
        };
        let committed = local.is_some_and(|m| m.local_media.values().any(|n| n == name));
        if !committed && path.try_exists()? {
            let meta = path.symlink_metadata()?;
            if !no_link(&meta) || !meta.is_file() {
                continue;
            }
            fs::remove_file(path)?;
        }
        fs::remove_file(entry.path())?;
    }
    Ok(())
}

fn check_id(id: &str) -> ImportResult<()> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err("短文原帖 ID 不是数字".into());
    }
    Ok(())
}

fn no_link(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Reparse points include Windows directory junctions as well as symlinks.
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !meta.is_symlink()
}

fn check_directory(path: &Path, create: bool) -> ImportResult<()> {
    if create {
        match fs::create_dir(path) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    let meta = path.symlink_metadata()?;
    if !no_link(&meta) || !meta.is_dir() {
        return Err("短文媒体目录不安全".into());
    }
    Ok(())
}

fn media_dir(data: &Path, id: &str, create: bool) -> ImportResult<PathBuf> {
    check_id(id)?;
    check_directory(data, false)?;
    let mut dir = data.to_owned();
    for component in ["采集数据", "X短文", id] {
        dir.push(component);
        check_directory(&dir, create)?;
    }
    Ok(dir)
}

fn media_path(data: &Path, id: &str, name: &str) -> ImportResult<PathBuf> {
    let (stem, extension) = name.split_once('.').ok_or("短文媒体文件名无效")?;
    let token = stem.strip_prefix("media-").ok_or("短文媒体文件名无效")?;
    if token.is_empty()
        || !token.bytes().all(|b| b.is_ascii_alphanumeric())
        || extension.is_empty()
        || !extension.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Err("短文媒体文件名无效".into());
    }
    Ok(media_dir(data, id, false)?.join(name))
}

fn open_media(
    data: &Path,
    id: &str,
    name: &str,
    source: &PostMediaSource,
) -> ImportResult<(File, Vec<u8>)> {
    let path = media_path(data, id, name)?;
    let meta = path.symlink_metadata()?;
    let limit = source.max_bytes as u64;
    if !no_link(&meta) || !meta.is_file() || meta.len() == 0 || meta.len() > limit {
        return Err("短文媒体文件不安全或大小无效".into());
    }
    let mut file = File::open(&path)?;
    let opened = file.metadata()?;
    if !no_link(&opened) || !opened.is_file() || opened.len() == 0 || opened.len() > limit {
        return Err("短文媒体文件不安全或大小无效".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (meta.dev(), meta.ino()) != (opened.dev(), opened.ino()) {
            return Err("短文媒体文件已被替换".into());
        }
    }
    let mut header = Vec::with_capacity(12);
    Read::by_ref(&mut file).take(12).read_to_end(&mut header)?;
    if source.format.extension(&header) != name.split_once('.').map(|(_, extension)| extension) {
        return Err("短文媒体文件格式不符".into());
    }
    Ok((file, header))
}
