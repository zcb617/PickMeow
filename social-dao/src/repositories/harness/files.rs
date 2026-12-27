use super::{Result, SKILL_DIR};
use std::{
    fs::{self, Metadata, Permissions},
    io::{ErrorKind, Write},
    path::Path,
};
use tempfile::NamedTempFile;

fn metadata(path: &Path) -> Result<Option<Metadata>> {
    match path.symlink_metadata() {
        Ok(m) if m.is_symlink() => Err("目标是符号链接，已拒绝操作"),
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(_) => Err("无法检查路径，请检查访问权限"),
    }
}
fn writable(m: &Metadata) -> Result<()> {
    #[cfg(unix)]
    if m.permissions().readonly() {
        return Err("配置文件或目录只读");
    }
    #[cfg(not(unix))]
    if m.is_file() && m.permissions().readonly() {
        return Err("配置文件只读");
    }
    Ok(())
}
pub(super) fn directory(path: &Path) -> Result<()> {
    if let Some(m) = metadata(path)? {
        if !m.is_dir() {
            return Err("客户端路径不是目录");
        }
        writable(&m)?;
    }
    Ok(())
}
pub(super) fn read(path: &Path) -> Result<Option<String>> {
    let mut ancestor = path.parent();
    while let Some(dir) = ancestor {
        if metadata(dir)?.is_some() {
            directory(dir)?;
            break;
        }
        ancestor = dir.parent();
    }
    let Some(m) = metadata(path)? else {
        return Ok(None);
    };
    if !m.is_file() {
        return Err("配置或 Skill 不是普通文件");
    }
    writable(&m)?;
    fs::read_to_string(path)
        .map(Some)
        .map_err(|_| "文件无法读取或不是 UTF-8")
}
fn atomic(
    path: &Path,
    content: &str,
    permissions: Option<Permissions>,
    create_only: bool,
) -> Result<()> {
    let parent = path.parent().ok_or("无效的配置目录")?;
    fs::create_dir_all(parent).map_err(|_| "无法创建客户端配置目录")?;
    let mut temp = NamedTempFile::new_in(parent).map_err(|_| "无法创建同目录临时文件")?;
    temp.write_all(content.as_bytes())
        .map_err(|_| "临时文件写入失败")?;
    #[cfg(unix)]
    let permissions = Some(permissions.unwrap_or_else(|| {
        use std::os::unix::fs::PermissionsExt;
        Permissions::from_mode(0o600)
    }));
    if let Some(p) = permissions {
        temp.as_file()
            .set_permissions(p)
            .map_err(|_| "无法保留文件权限")?;
    }
    temp.as_file().sync_all().map_err(|_| "临时文件同步失败")?;
    if create_only {
        temp.persist_noclobber(path)
            .map_err(|_| "无法新建配置，文件可能已被其他程序创建")?;
    } else {
        temp.persist(path).map_err(|_| "无法原子替换文件")?;
    }
    Ok(())
}
const CHANGED: &str = "文件已被其他程序修改，请重新检测";
pub(super) fn replace(path: &Path, old: Option<&str>, new: &str) -> Result<()> {
    if old == Some(new) {
        return Ok(());
    }
    if read(path)?.as_deref() != old {
        return Err(CHANGED);
    }
    let permissions = metadata(path)?.map(|m| m.permissions());
    if let Some(original) = old {
        let mut backup = path.as_os_str().to_owned();
        backup.push(".social-workspace.bak");
        let backup = Path::new(&backup);
        if metadata(backup)?.is_some_and(|m| !m.is_file()) {
            return Err("备份目标不是普通文件");
        }
        atomic(backup, original, permissions.clone(), false)
            .map_err(|_| "备份失败，未改写原文件")?;
        if read(path)?.as_deref() != old {
            return Err(CHANGED);
        }
    }
    atomic(path, new, permissions, old.is_none())
}
pub(super) fn restore(path: &Path, next: &str, original: Option<&str>) -> Result<()> {
    if read(path)?.as_deref() != Some(next) {
        return Err(CHANGED);
    }
    if let Some(old) = original {
        atomic(path, old, metadata(path)?.map(|m| m.permissions()), false)
    } else {
        fs::remove_file(path).map_err(|_| "回滚失败")
    }
}
pub(super) fn remove_skill(skill: &Path) -> Result<()> {
    let dir = skill
        .parent()
        .filter(|p| p.ends_with(Path::new("skills").join(SKILL_DIR)))
        .ok_or("拒绝删除其他 Skill")?;
    directory(dir)?;
    match fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(_) => Err("无法移除 social-library"),
    }
}
