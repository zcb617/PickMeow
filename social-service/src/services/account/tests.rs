use super::*;
use crate::{db, repositories::archive::sync};
use rusqlite::Connection;

#[test]
fn profiles_are_canonical_and_limited_to_accounts() -> ImportResult<()> {
    assert_eq!(
        nickname_syllables("数字生命卡兹克AI"),
        ["shu", "zi", "sheng", "ming", "ka", "zi", "ke", "a", "i"]
    );
    assert_eq!(
        parse_profile(" https://www.x.com/Example/?s=20 ")?.url,
        "https://x.com/Example"
    );
    assert_eq!(
        parse_profile("https://youtube.com/@AI%E9%9A%8F%E9%A3%8E#x")?.handle,
        "AI随风"
    );
    for url in [
        "http://x.com/a",
        "https://x.com.evil.test/a",
        "https://test@x.com/a",
        "https://x.com/a/status/123",
        "https://x.com/home",
        "https://x.com/a%2fb",
        "https://x.com/木子",
        "https://youtube.com/watch?v=123",
        "https://youtube.com/@",
        "https://youtube.com/@a/videos",
        "https://youtube.com/@foo%3Fbar",
        "https://x.com:3000/abc",
    ] {
        assert!(parse_profile(url).is_err(), "{url}");
    }
    Ok(())
}

#[test]
fn manual_follows_keep_platforms_independent() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    follow(data, "https://x.com/ExampleDomain", "X", "")?;
    follow(data, "https://youtube.com/@ExampleDomain", "YouTube", "")?;
    let all = list(data)?;
    assert_eq!((all.len(), accounts(data)?.len()), (2, 1));
    let x = require_collectable(data, "exampledomain")?;
    let yt = all
        .iter()
        .find(|a| {
            a.profile.platform == Platform::Youtube
                && a.profile.handle.eq_ignore_ascii_case("exampledomain")
        })
        .unwrap();
    assert_ne!(x.id, yt.id);
    assert!(!yt.enabled);
    set_collection_enabled(data, yt.id, true)?;
    assert!(Accounts::open(data)?.get(yt.id)?.enabled);
    assert_eq!(accounts(data)?.len(), 1);
    assert!(follow(data, "https://x.com/EXAMPLEDOMAIN", "重复", "").is_err());
    edit(data, x.id, "  新名字 ", " 笔记 ")?;
    set_collection_enabled(data, x.id, false)?;
    assert!(require_collectable(data, "ExampleDomain").is_err());
    assert!(accounts(data)?.is_empty());
    let changed = Accounts::open(data)?.get(x.id)?;
    assert_eq!(
        (changed.name.as_str(), changed.notes.as_str()),
        ("新名字", "笔记")
    );
    assert_eq!(Accounts::open(data)?.get(yt.id)?.name, yt.name);
    set_collection_enabled(data, x.id, true)?;
    assert_eq!(require_collectable(data, "ExampleDomain")?.id, x.id);
    unfollow(data, x.id)?;
    unfollow(data, x.id)?;
    assert!(edit(data, x.id, "旧表单", "").is_err());
    assert_eq!(list(data)?.len(), 1);
    assert!(require_collectable(data, "ExampleDomain").is_err());
    assert_eq!(follow(data, "https://x.com/exampledomain", "", "")?, x.id);
    let id = follow(data, "https://www.youtube.com/@测试频道", "", "新频道")?;
    assert_eq!(Accounts::open(data)?.get(id)?.name, "测试频道");
    assert!(!Accounts::open(data)?.get(id)?.enabled);
    assert_eq!(accounts(data)?.len(), 1);
    let enabled = follow_with_youtube(data, "https://www.youtube.com/@Other", "", "", Some(true))?;
    assert!(Accounts::open(data)?.get(enabled)?.enabled);
    let x_default = follow_with_youtube(data, "https://x.com/other", "", "", Some(false))?;
    assert!(Accounts::open(data)?.get(x_default)?.enabled);
    Ok(())
}

#[test]
fn v2_migration_preserves_checkpoints_history_and_unlisted_accounts() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let old = Connection::open(data.join("library.sqlite"))?;
    old.execute_batch(include_str!(
        "../../../../social-dao/src/migrations/001_library.sql"
    ))?;
    old.execute_batch(include_str!(
        "../../../../social-dao/src/migrations/002_author_sync.sql"
    ))?;
    old.execute_batch("INSERT INTO author_sync VALUES('DEMO88',5,17),('absent_123',7,NULL);
        INSERT INTO articles(article_id,source_url,author_handle,author_name,title,body,content_state,archive_root,relative_dir)
        VALUES('123','https://x.com/demo88/status/123','@demo88','A','标题','正文','full','目录','A/标题');
        INSERT INTO favorites VALUES('123',42);")?;
    drop(old);
    assert!(list(data)?.is_empty());
    let id = follow(data, "https://x.com/demo88", "", "")?;
    assert_eq!(sync::anchor(data, id, 100, 200)?, 17);
    let db = db::open(data)?;
    db.execute(
        "INSERT INTO account_sync(account_id,content_type,initial_from_ms) VALUES(?1,'post',9)",
        [id],
    )?;
    sync::finish(data, id, Some(200), None)?;
    assert_eq!(db.query_row("SELECT initial_from_ms FROM account_sync WHERE content_type='post' AND through_ms IS NULL",[],|r|r.get::<_,i64>(0))?,9);
    unfollow(data, id)?;
    assert_eq!(
        db.query_row("SELECT count(*) FROM inbox WHERE is_favorite", [], |r| r
            .get::<_, i64>(0))?,
        1
    );
    assert!(require_collectable(data, "absent_123").is_err());
    let absent = follow(data, "https://x.com/absent_123", "", "")?;
    assert_eq!(sync::anchor(data, absent, 100, 200)?, 7);
    assert_eq!(follow(data, "https://x.com/demo88", "", "")?, id);
    assert_eq!(sync::anchor(data, id, 100, 300)?, 200);
    Ok(())
}

#[test]
fn reopening_never_adds_follows() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    assert!(list(data)?.is_empty());
    assert!(accounts(data)?.is_empty());
    let id = follow(data, "https://x.com/test", "测试", "")?;
    assert_eq!(list(data)?.len(), 1);
    assert_eq!(require_collectable(data, "test")?.id, id);
    unfollow(data, id)?;
    assert!(list(data)?.is_empty());
    assert!(accounts(data)?.is_empty());
    Ok(())
}

#[test]
fn youtube_pause_excludes_only_the_schedule_and_previous_slots_stay_excluded() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let x = follow(data, "https://x.com/Same", "", "")?;
    let id = follow(data, "https://youtube.com/@Same", "", "")?;
    assert!(scheduled_youtube_channels(data, i64::MAX)?.is_empty());
    assert_eq!(youtube_channels(data, Some(&[id, id]))?.len(), 1);
    assert!(youtube_channels(data, Some(&[id, x])).is_err());
    assert!(youtube_channels(data, Some(&[])).is_err());

    set_collection_enabled(data, id, true)?;
    assert_eq!(scheduled_youtube_channels(data, i64::MAX)?[0].id, id);
    let slot = crate::db::open(data)?.query_row(
        "SELECT youtube_enabled_ms FROM followed_accounts WHERE id=?1",
        [id],
        |row| row.get::<_, i64>(0),
    )?;
    assert!(scheduled_youtube_channels(data, slot)?.is_empty());
    edit(data, id, "名称变动", "备注")?;
    assert_eq!(scheduled_youtube_channels(data, slot + 1)?[0].id, id);
    set_collection_enabled(data, id, false)?;
    assert!(scheduled_youtube_channels(data, i64::MAX)?.is_empty());
    assert_eq!(youtube_channels(data, None)?[0].id, id);

    bind_youtube_channel(data, id, "UC0123456789012345678901")?;
    let second = follow(data, "https://youtube.com/@Other", "", "")?;
    assert!(bind_youtube_channel(data, second, "UC0123456789012345678901").is_err());
    assert!(youtube_channel_id(data, x).is_err());
    unfollow(data, id)?;
    assert!(youtube_channels(data, Some(&[id])).is_err());
    Ok(())
}
