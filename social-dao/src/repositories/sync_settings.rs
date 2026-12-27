use crate::models::{sync_settings::SyncSettings, ImportResult};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

fn checked_path(root: &Path) -> ImportResult<PathBuf> {
    let path = root.join("sync.json");
    for target in [root, path.as_path()] {
        match target.symlink_metadata() {
            Ok(meta) if meta.is_symlink() => return Err("同步参数路径不能是符号链接".into()),
            Ok(meta)
                if (target == root && !meta.is_dir()) || (target == path && !meta.is_file()) =>
            {
                return Err("同步参数路径类型不正确".into());
            }
            Ok(_) => (),
            Err(e) if e.kind() == ErrorKind::NotFound => (),
            Err(e) => return Err(format!("无法检查同步参数路径：{e}").into()),
        }
    }
    Ok(path)
}

pub fn load(root: &Path) -> ImportResult<SyncSettings> {
    let bytes = match fs::read(checked_path(root)?) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(SyncSettings::default()),
        Err(e) => return Err(format!("无法读取同步参数：{e}").into()),
    };
    serde_json::from_slice(&bytes).map_err(|_| "同步参数文件格式错误".into())
}

pub fn save(root: &Path, settings: SyncSettings) -> ImportResult<()> {
    let path = checked_path(root)?;
    let write = || -> ImportResult<()> {
        fs::create_dir_all(root)?;
        let mut tmp = tempfile::NamedTempFile::new_in(root)?;
        serde_json::to_writer(&mut tmp, &settings)?;
        tmp.as_file().sync_all()?;
        tmp.persist(path)?;
        Ok(())
    };
    write().map_err(|e| format!("无法保存同步参数：{e}").into())
}
