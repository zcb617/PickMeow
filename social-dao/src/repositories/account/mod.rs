use crate::{
    db,
    models::{
        account::{Follow, Platform, Profile},
        ImportResult,
    },
};
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::path::Path;

pub struct Accounts(Connection);

// A pasted video may predate the follow. Use its handle only if it identifies one
// channel and that channel is not already bound to another account.
const FIELDS: &str = "SELECT id,platform,handle,profile_url,display_name,notes,collection_enabled,
    CASE WHEN platform='youtube' THEN coalesce(platform_user_id, (
        SELECT min(v.channel_id) FROM youtube_videos v WHERE v.channel_handle_key=f.handle_key
        HAVING count(DISTINCT v.channel_id)=1 AND min(v.channel_id) NOT IN (
            SELECT platform_user_id FROM followed_accounts
            WHERE platform='youtube' AND platform_user_id IS NOT NULL
        )
    )) END
    FROM followed_accounts f WHERE is_following=1";

fn read(row: &Row<'_>) -> rusqlite::Result<Follow> {
    let platform = match row.get::<_, String>(1)?.as_str() {
        "x" => Platform::X,
        "youtube" => Platform::Youtube,
        "bilibili" => Platform::Bilibili,
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    Ok(Follow {
        id: row.get(0)?,
        profile: Profile {
            platform,
            handle: row.get(2)?,
            url: row.get(3)?,
        },
        name: row.get(4)?,
        notes: row.get(5)?,
        enabled: row.get(6)?,
        youtube_archive_id: row.get(7)?,
    })
}

fn insert(
    db: &Connection,
    profile: &Profile,
    name: &str,
    notes: &str,
    enabled: bool,
) -> ImportResult<Option<i64>> {
    Ok(db.query_row(
        "INSERT INTO followed_accounts(platform,handle,handle_key,display_name,profile_url,notes,
            is_following,collection_enabled,youtube_enabled_ms,bilibili_enabled_ms,platform_user_id)
         VALUES(?1,?2,?3,?4,?5,?6,1,?7,
            CASE WHEN ?1='youtube' AND ?7 THEN CAST(unixepoch('subsec') * 1000 AS INTEGER) END,
            CASE WHEN ?1='bilibili' AND ?7 THEN CAST(unixepoch('subsec') * 1000 AS INTEGER) END,
            CASE WHEN ?1='bilibili' THEN ?2 END)
         ON CONFLICT(platform,handle_key) DO UPDATE SET handle=excluded.handle,
            display_name=excluded.display_name,profile_url=excluded.profile_url,notes=excluded.notes,
            is_following=1,collection_enabled=excluded.collection_enabled,updated_ms=excluded.updated_ms,
            youtube_enabled_ms=excluded.youtube_enabled_ms,bilibili_enabled_ms=excluded.bilibili_enabled_ms
         WHERE is_following=0 RETURNING id",
        params![profile.platform.key(), profile.handle, profile.handle.to_lowercase(), name, profile.url, notes, enabled],
        |row| row.get(0),
    ).optional()?)
}

impl Accounts {
    pub fn open(data: &Path) -> ImportResult<Self> {
        Ok(Self(db::open(data)?))
    }

    pub fn list(&self) -> ImportResult<Vec<Follow>> {
        let mut stmt = self.0.prepare(&format!("{FIELDS} ORDER BY id"))?;
        let rows = stmt.query_map([], read)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn get(&self, id: i64) -> ImportResult<Follow> {
        self.0
            .query_row(&format!("{FIELDS} AND id=?1"), [id], read)
            .optional()?
            .ok_or_else(|| "该账号已不在关注名单中".into())
    }

    pub fn find(&self, platform: Platform, handle: &str) -> ImportResult<Option<Follow>> {
        Ok(self
            .0
            .query_row(
                &format!("{FIELDS} AND platform=?1 AND handle_key=?2"),
                params![platform.key(), handle.to_lowercase()],
                read,
            )
            .optional()?)
    }

    pub fn follow(
        &self,
        profile: &Profile,
        name: &str,
        notes: &str,
        enabled: bool,
    ) -> ImportResult<Option<i64>> {
        insert(&self.0, profile, name, notes, enabled)
    }

    pub fn edit(&self, id: i64, name: &str, notes: &str) -> ImportResult<()> {
        let changed = self.0.execute(
            "UPDATE followed_accounts SET display_name=?2, notes=?3,
            updated_ms=CAST(unixepoch('subsec') * 1000 AS INTEGER) WHERE id=?1 AND is_following=1",
            params![id, name, notes],
        )?;
        if changed == 0 {
            return Err("该账号已不在关注名单中".into());
        }
        Ok(())
    }

    pub fn set_state(&self, id: i64, following: bool, enabled: bool) -> ImportResult<()> {
        let changed = self.0.execute(
            "UPDATE followed_accounts SET is_following=?2,collection_enabled=?3,
            youtube_enabled_ms=CASE WHEN platform='youtube' AND ?3 THEN
                coalesce(youtube_enabled_ms,CAST(unixepoch('subsec') * 1000 AS INTEGER)) END,
            bilibili_enabled_ms=CASE WHEN platform='bilibili' AND ?3 THEN
                coalesce(bilibili_enabled_ms,CAST(unixepoch('subsec') * 1000 AS INTEGER)) END,
            updated_ms=CAST(unixepoch('subsec') * 1000 AS INTEGER) WHERE id=?1 AND is_following=1",
            params![id, following, enabled],
        )?;
        if changed == 0 && following {
            return Err("该账号已不在关注名单中".into());
        }
        Ok(())
    }

    pub fn youtube_scheduled(&self, planned_ms: i64) -> ImportResult<Vec<Follow>> {
        let mut stmt = self.0.prepare(&format!(
            "{FIELDS} AND platform='youtube' AND collection_enabled=1 AND youtube_enabled_ms<?1 ORDER BY id"
        ))?;
        let rows = stmt.query_map([planned_ms], read)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn bilibili_scheduled(&self, planned_ms: i64) -> ImportResult<Vec<Follow>> {
        let mut stmt = self.0.prepare(&format!(
            "{FIELDS} AND platform='bilibili' AND collection_enabled=1 AND bilibili_enabled_ms<?1 ORDER BY id"
        ))?;
        let rows = stmt.query_map([planned_ms], read)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_bilibili_profile(
        &self,
        id: i64,
        channel_id: &str,
        name: &str,
        avatar: Option<&str>,
    ) -> ImportResult<()> {
        let tx = self.0.unchecked_transaction()?;
        let matches = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM followed_accounts WHERE id=?1 AND platform='bilibili'
                AND is_following=1 AND platform_user_id=?2 AND handle=?2)",
            params![id, channel_id],
            |r| r.get::<_, bool>(0),
        )?;
        if !matches {
            return Err("该 UP 主已不在 B 站关注名单中或 UID 不符".into());
        }
        tx.execute(
            "UPDATE followed_accounts SET display_name=?2,updated_ms=CAST(unixepoch('subsec') * 1000 AS INTEGER)
             WHERE id=?1 AND (display_name=handle OR display_name=(SELECT name FROM bilibili_channel_profiles WHERE channel_id=?3))",
            params![id, name, channel_id],
        )?;
        tx.execute(
            "INSERT INTO bilibili_channel_profiles(channel_id,name,avatar_data_url) VALUES(?1,?2,?3)
             ON CONFLICT(channel_id) DO UPDATE SET name=excluded.name,
             avatar_data_url=coalesce(excluded.avatar_data_url,bilibili_channel_profiles.avatar_data_url)",
            params![channel_id, name, avatar],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn bilibili_avatars(&self) -> ImportResult<std::collections::BTreeMap<String, String>> {
        let mut stmt = self.0.prepare("SELECT channel_id,avatar_data_url FROM bilibili_channel_profiles WHERE avatar_data_url IS NOT NULL")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn youtube_channel_id(&self, id: i64) -> ImportResult<Option<String>> {
        self.0.query_row(
            "SELECT platform_user_id FROM followed_accounts WHERE id=?1 AND platform='youtube' AND is_following=1",
            [id],
            |r| r.get(0),
        ).optional()?.ok_or_else(|| "该频道已不在 YouTube 关注名单中".into())
    }

    pub fn save_youtube_profile(
        &self,
        id: i64,
        channel_id: &str,
        name: &str,
        avatar: Option<&str>,
    ) -> ImportResult<()> {
        let tx = self.0.unchecked_transaction()?;
        self.bind_youtube_channel(id, channel_id)?;
        // Keep an explicitly edited nickname independent of the public channel name.
        tx.execute(
            "UPDATE followed_accounts SET display_name=?2,updated_ms=CAST(unixepoch('subsec') * 1000 AS INTEGER)
             WHERE id=?1 AND (display_name=handle OR display_name=(SELECT name FROM youtube_channel_profiles WHERE channel_id=?3))",
            params![id, name, channel_id],
        )?;
        tx.execute(
            "INSERT INTO youtube_channel_profiles(channel_id,name,avatar_data_url) VALUES(?1,?2,?3)
             ON CONFLICT(channel_id) DO UPDATE SET name=excluded.name,
             avatar_data_url=coalesce(excluded.avatar_data_url,youtube_channel_profiles.avatar_data_url)",
            params![channel_id, name, avatar],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn youtube_avatars(&self) -> ImportResult<std::collections::BTreeMap<String, String>> {
        let mut stmt = self.0.prepare("SELECT channel_id,avatar_data_url FROM youtube_channel_profiles WHERE avatar_data_url IS NOT NULL")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn bind_youtube_channel(&self, id: i64, channel_id: &str) -> ImportResult<()> {
        if channel_id.is_empty() {
            return Err("YouTube 频道编号为空".into());
        }
        let changed = self.0.execute(
            "UPDATE followed_accounts SET platform_user_id=?2
             WHERE id=?1 AND platform='youtube' AND is_following=1
               AND (platform_user_id IS NULL OR platform_user_id=?2)
               AND NOT EXISTS(SELECT 1 FROM followed_accounts
                    WHERE platform='youtube' AND platform_user_id=?2 AND id<>?1)",
            params![id, channel_id],
        )?;
        if changed == 0 {
            return Err("无法绑定 YouTube 频道：关注已取消或频道编号冲突".into());
        }
        Ok(())
    }
}
