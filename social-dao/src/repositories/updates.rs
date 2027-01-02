use crate::models::{
    updates::{Manifest, UpdateSettings},
    ImportResult,
};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::Path,
};

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> ImportResult<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn write(root: &Path, name: &str, value: &impl serde::Serialize) -> ImportResult<()> {
    fs::create_dir_all(root)?;
    let mut tmp = tempfile::NamedTempFile::new_in(root)?;
    serde_json::to_writer(&mut tmp, value)?;
    tmp.as_file().sync_all()?;
    tmp.persist(root.join(name))?;
    Ok(())
}

pub fn settings(data: &Path) -> ImportResult<UpdateSettings> {
    // Compatibility belongs to the file boundary; new IPC requests still require all fields.
    let Some(mut saved) = read::<serde_json::Value>(&data.join("updates.json"))? else {
        return Ok(UpdateSettings::default());
    };
    let fields = saved.as_object_mut().ok_or("更新设置格式无效")?;
    let old_check = fields
        .get("autoCheck")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    for (name, fallback) in [
        ("checkIntervalHours", serde_json::json!(6)),
        ("ytdAutoCheck", old_check),
        ("ytdAutoDownload", serde_json::json!(false)),
        ("ytdCheckIntervalHours", serde_json::json!(6)),
    ] {
        fields.entry(name).or_insert(fallback);
    }
    Ok(serde_json::from_value(saved)?)
}
pub fn save(data: &Path, settings: UpdateSettings) -> ImportResult<()> {
    write(data, "updates.json", &settings)
}
pub fn cached(cache: &Path) -> ImportResult<Option<Manifest>> {
    read(&cache.join("latest.json"))
}
pub fn remember(cache: &Path, manifest: &Manifest) -> ImportResult<()> {
    write(cache, "latest.json", manifest)
}
pub fn clean_interrupted(cache: &Path) {
    if let Ok(entries) = fs::read_dir(cache) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("package-") && name.ends_with(".part") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}
pub fn remove_package(cache: &Path, filename: &str) {
    let _ = fs::remove_file(cache.join(filename));
}
pub fn forget(cache: &Path, filename: &str) {
    remove_package(cache, filename);
    let _ = fs::remove_file(cache.join("latest.json"));
}
pub fn downloaded(cache: &Path, filename: &str) -> bool {
    cache.join(filename).is_file()
}

// Dropping the transfer (including cancellation) removes the incomplete file.
pub struct Transfer(tempfile::NamedTempFile);
impl Transfer {
    pub fn begin(cache: &Path) -> ImportResult<Self> {
        fs::create_dir_all(cache)?;
        Ok(Self(
            tempfile::Builder::new()
                .prefix("package-")
                .suffix(".part")
                .tempfile_in(cache)?,
        ))
    }
    pub fn append(&mut self, bytes: &[u8]) -> ImportResult<()> {
        Ok(self.0.write_all(bytes)?)
    }
    pub fn finish(self, cache: &Path, filename: &str) -> ImportResult<()> {
        self.0.as_file().sync_all()?;
        self.0.persist(cache.join(filename))?;
        Ok(())
    }
}
