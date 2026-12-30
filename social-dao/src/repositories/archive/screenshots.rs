use std::{
    fs,
    io::{self, Write},
    path::Path,
};

const LIMIT: usize = 50;

pub fn save(data: &Path, handle: &str, post: Option<&str>, image: &[u8]) -> io::Result<String> {
    let dir = data.join("采集失败截图");
    fs::create_dir_all(&dir)?;
    let time = chrono::Utc::now().format("%Y%m%dT%H%M%S%.3fZ");
    let label = format!("{handle}-{}", post.unwrap_or("专栏")).replace(['/', '\\', ':'], "_");
    let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
    temp.write_all(image)?;
    let suffix = temp.path().file_name().unwrap().to_string_lossy();
    let saved = format!("X-{time}-{label}-{suffix}.jpg");
    temp.persist_noclobber(dir.join(&saved))?;

    let mut files = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("X-") && name.ends_with(".jpg") && entry.file_type()?.is_file() {
            files.push(entry.path());
        }
    }
    files.sort_unstable();
    for path in files.into_iter().rev().skip(LIMIT) {
        fs::remove_file(path)?;
    }
    Ok(saved)
}

pub fn short_post_images(data: &Path, id: i64) -> std::collections::HashMap<String, String> {
    let marker = format!("-短文-{id}-");
    fs::read_dir(data.join("采集失败截图"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let (prefix, _) = name.strip_prefix("X-")?.split_once(&marker)?;
            let (_, handle) = prefix.split_once('-')?;
            if !name.ends_with(".jpg") || !entry.file_type().ok()?.is_file() {
                return None;
            }
            Some((handle.to_owned(), name))
        })
        .collect()
}

pub fn read(data: &Path, name: &str) -> crate::models::ImportResult<Vec<u8>> {
    if !name.starts_with("X-") || !name.ends_with(".jpg") || name.contains(['/', '\\', ':']) {
        return Err("截图标识无效".into());
    }
    let path = data.join("采集失败截图").join(name);
    if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= 16 * 1024 * 1024) {
        return Err("截图已过期或不可用（仅保留最近 50 张）".into());
    }
    Ok(fs::read(path)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_recent_screenshots_and_unrelated_files() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("采集失败截图");
        fs::create_dir(&dir)?;
        fs::write(dir.join("other.jpg"), [])?;
        for i in 0..LIMIT {
            fs::write(dir.join(format!("X-000-{i:02}.jpg")), [])?;
        }
        save(tmp.path(), "author", None, b"sample")?;
        assert_eq!(fs::read_dir(&dir)?.count(), LIMIT + 1);
        assert!(!dir.join("X-000-00.jpg").exists());
        assert!(dir.join("other.jpg").exists());
        Ok(())
    }
}
