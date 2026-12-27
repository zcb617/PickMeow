use rusqlite::Connection;
use std::{error::Error, fs, path::Path};

type DbResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

mod migration;
static MIGRATIONS: std::sync::LazyLock<Vec<(&str, &str)>> = std::sync::LazyLock::new(|| {
    include_str!(concat!(env!("OUT_DIR"), "/migrations.bundle"))
        .split_terminator('\0')
        .map(|entry| entry.split_once('\n').expect("构建时迁移清单格式错误"))
        .collect()
});

fn target() -> i64 {
    MIGRATIONS.len() as i64
}

fn connect(directory: &Path) -> DbResult<Connection> {
    fs::create_dir_all(directory)?;
    let db = Connection::open(directory.join("library.sqlite"))?;
    db.pragma_update(None, "foreign_keys", true)?;
    Ok(db)
}

// Keep the advisory lock for the application lifetime: a newer client must not
// migrate the library while this client is still serving requests.
pub fn startup(directory: &Path) -> DbResult<fs::File> {
    fs::create_dir_all(directory)?;
    let lock = fs::File::options()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(directory.join("library.lock"))?;
    lock.try_lock()
        .map_err(|e| format!("无法锁定素材库，请先退出其他客户端：{e}"))?;
    let db = connect(directory)?;
    migration::prepare(directory, &db, &MIGRATIONS)?;
    Ok(lock)
}

pub fn open(directory: &Path) -> DbResult<Connection> {
    let db = connect(directory)?;
    // Non-UI callers (including isolated service tests) can also initialize a library.
    if migration::version(&db)? != target() {
        static INITIALIZE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = INITIALIZE.lock().map_err(|_| "素材库升级失败，请重启")?;
        if migration::version(&db)? != target() {
            startup(directory)?;
        }
    }
    Ok(db)
}

#[cfg(test)]
fn article_count(directory: &Path) -> DbResult<i64> {
    let db = open(directory)?;
    Ok(db.query_row("SELECT count(*) FROM articles", [], |row| row.get(0))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrate_v1_with_existing_content() -> DbResult<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let db = Connection::open(dir.join("library.sqlite"))?;
        db.execute_batch(include_str!("migrations/001_library.sql"))?;
        db.execute_batch("INSERT INTO articles (article_id,source_url,author_handle,author_name,title,body,
            content_state,archive_root,relative_dir) VALUES ('12','https://x.com/a/status/12','@a','A','标题','正文','full','目录','A/标题');
            INSERT INTO favorites VALUES ('12',42);
            INSERT INTO metric_snapshots(article_id,collected_ms,collected_raw,views,metrics_raw) VALUES ('12',42,'time',17,'{}');")?;
        drop(db);
        let upgraded = open(dir)?;
        assert_eq!(
            upgraded.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
            target()
        );
        assert_eq!(
            upgraded.query_row("SELECT views FROM inbox WHERE is_favorite", [], |r| r
                .get::<_, i64>(0))?,
            17
        );
        assert_eq!(
            upgraded.query_row("SELECT count(*) FROM account_sync", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        Ok(())
    }

    #[test]
    fn reopening_preserves_articles_and_favorites() -> DbResult<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("测试 素材库");
        assert_eq!(article_count(&dir)?, 0);
        let db = open(&dir)?;
        db.execute_batch(
            "INSERT INTO articles (article_id, source_url, author_handle, author_name, title,
             body, content_state, archive_root, relative_dir) VALUES
             ('1111111111111111112', 'https://x.com/example/status/1111111111111111112',
              '@example', '示例', '测试标题', '正文', 'full', '根目录', '示例/测试');
             INSERT INTO favorites VALUES ('1111111111111111112', 1);",
        )?;
        drop(db);
        assert_eq!(article_count(&dir)?, 1);
        let db = open(&dir)?;
        let id: String =
            db.query_row("SELECT article_id FROM inbox WHERE is_favorite", [], |r| {
                r.get(0)
            })?;
        assert_eq!(id, "1111111111111111112");
        assert!(db.execute("DELETE FROM articles", []).is_err());
        Ok(())
    }
}
