use super::{fs, Connection, DbResult, Path};
use rusqlite::backup::{Backup, StepResult};
use std::{path::PathBuf, time::Instant};

#[cfg(test)]
mod tests;

pub(super) fn version(db: &Connection) -> DbResult<i64> {
    Ok(db.pragma_query_value(None, "user_version", |r| r.get(0))?)
}

fn integrity(db: &Connection) -> DbResult<()> {
    let result: String = db.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if result != "ok" {
        return Err(format!("完整性检查失败：{result}").into());
    }
    if db.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err("外键检查失败".into());
    }
    Ok(())
}

// Derive the expected schema from the shipped scripts, never from a second
// hand-maintained list. This also detects two branches using the same version.
fn schema(db: &Connection) -> DbResult<Vec<(String, String)>> {
    let mut stmt = db.prepare(
        "SELECT name, sql FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*' ORDER BY type, name",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get(0)?, r.get::<_, String>(1)?.replace("\r\n", "\n")))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn verify_schema(db: &Connection, expected: &Connection) -> DbResult<()> {
    let actual = schema(db)?;
    let required = schema(expected)?;
    if actual != required {
        let object = required
            .iter()
            .find(|item| !actual.contains(item))
            .or_else(|| actual.iter().find(|item| !required.contains(item)))
            .map(|(name, _)| name.as_str())
            .unwrap_or("对象顺序");
        return Err(format!(
            "数据库结构与版本不符（{object}），请核对分支、迁移历史和备份，勿手改版本号"
        )
        .into());
    }
    Ok(())
}

fn backup(directory: &Path, db: &Connection, from: i64) -> DbResult<PathBuf> {
    let folder = directory.join("backups");
    fs::create_dir_all(&folder)?;
    if !folder.symlink_metadata()?.is_dir() {
        return Err("备份路径必须为独立目录".into());
    }
    let temp = tempfile::NamedTempFile::new_in(&folder)?;
    {
        let mut dest = Connection::open(temp.path())?;
        if !matches!(Backup::new(db, &mut dest)?.step(-1)?, StepResult::Done) {
            return Err("数据库忙，未能完成快照".into());
        }
        // A source in WAL mode can leave a WAL-mode header in the copy.
        // Publish one self-contained file without temporary -wal/-shm sidecars.
        let mode: String = dest.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))?;
        if mode != "delete" {
            return Err("备份无法切换为独立文件".into());
        }
    }
    {
        let copy =
            Connection::open_with_flags(temp.path(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        if version(&copy)? != from {
            return Err("备份版本错误".into());
        }
        verify_schema(&copy, db)?;
        integrity(&copy)?;
    }
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S-%9f");
    let path = folder.join(format!("library-v{from}-{stamp}.sqlite"));
    temp.as_file().sync_all()?;
    temp.persist_noclobber(&path)?;
    #[cfg(unix)]
    fs::File::open(&folder)?.sync_all()?;
    Ok(path)
}

// Only rotate snapshots named by this manager; leave manual backups alone.
fn rotate(folder: &Path) -> DbResult<()> {
    let mut files = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some((v, stamp)) = name
            .to_str()
            .and_then(|s| s.strip_prefix("library-v"))
            .and_then(|s| s.strip_suffix(".sqlite"))
            .and_then(|s| s.split_once('-'))
        else {
            continue;
        };
        if v.parse::<u32>().is_ok()
            && stamp.len() == 25
            && chrono::NaiveDateTime::parse_from_str(stamp, "%Y%m%d-%H%M%S-%9f").is_ok()
            && entry.file_type()?.is_file()
        {
            files.push((stamp.to_owned(), entry.path()));
        }
    }
    files.sort();
    for (_, path) in files.iter().rev().skip(5) {
        fs::remove_file(path)?;
    }
    Ok(())
}

pub(super) fn prepare(directory: &Path, db: &Connection, scripts: &[(&str, &str)]) -> DbResult<()> {
    let from = version(db)?;
    let target = scripts.len() as i64;
    if from > target {
        return Err(format!(
            "素材库 V{from} 高于客户端支持的 V{target}，请升级客户端，禁止直接降级"
        )
        .into());
    }
    if from < 0 {
        return Err(format!("非法素材库版本：{from}").into());
    }
    let started = Instant::now();
    let mut stage = "检查原库";
    let mut snapshot = None;
    let result = (|| -> DbResult<()> {
        let expected = Connection::open_in_memory()?;
        for (_, sql) in &scripts[..from as usize] {
            expected.execute_batch(sql)?;
        }
        verify_schema(db, &expected)?;
        if from > 0 && from < target {
            stage = "创建并验证备份";
            let path = backup(directory, db, from)?;
            eprintln!("[数据库] V{from} → V{target}，备份：{}", path.display());
            snapshot = Some(path);
        }
        for (index, &(name, sql)) in scripts.iter().enumerate().skip(from as usize) {
            stage = name;
            eprintln!("[数据库] 执行 {name}");
            db.execute_batch(sql)?;
            if !db.is_autocommit() || version(db)? != index as i64 + 1 {
                return Err("迁移未提交或版本号错误".into());
            }
            expected.execute_batch(sql)?;
        }
        // Run on every application startup, even after a crash following COMMIT.
        stage = "校验结构、完整性和外键";
        verify_schema(db, &expected)?;
        integrity(db)?;
        Ok(())
    })();
    if let Err(error) = result {
        if !db.is_autocommit() {
            let _ = db.execute_batch("ROLLBACK");
        }
        let last = version(db)
            .map(|v| format!("V{v}"))
            .unwrap_or_else(|_| "未知".into());
        let backup = snapshot
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "本次未生成，请检查 backups 目录".into());
        return Err(format!("{stage}失败：{error}\n起始 V{from}，当前 {last}，目标 V{target}，耗时 {:?}\n备份：{backup}", started.elapsed()).into());
    }
    if snapshot.is_some() {
        if let Err(e) = rotate(&directory.join("backups")) {
            eprintln!("[数据库] 清理旧备份失败：{e}");
        }
    }
    eprintln!(
        "[数据库] {} V{from} → V{target} 校验通过，耗时 {:?}",
        directory.display(),
        started.elapsed()
    );
    Ok(())
}
