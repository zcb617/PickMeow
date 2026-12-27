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

const FIELDS: &str = "SELECT id,platform,handle,profile_url,display_name,notes,collection_enabled
    FROM followed_accounts WHERE is_following=1";

fn read(row: &Row<'_>) -> rusqlite::Result<Follow> {
    let platform = match row.get::<_, String>(1)?.as_str() {
        "x" => Platform::X,
        "youtube" => Platform::Youtube,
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
    })
}

fn insert(
    db: &Connection,
    profile: &Profile,
    name: &str,
    notes: &str,
    enabled: bool,
) -> ImportResult<i64> {
    let id = db.query_row(
        "INSERT INTO followed_accounts(platform,handle,handle_key,display_name,profile_url,notes,is_following,collection_enabled)
         VALUES(?1,?2,?3,?4,?5,?6,1,?7)
         ON CONFLICT(platform,handle_key) DO UPDATE SET handle=excluded.handle,
            display_name=excluded.display_name,profile_url=excluded.profile_url,notes=excluded.notes,
            is_following=1,collection_enabled=excluded.collection_enabled,updated_ms=excluded.updated_ms
         WHERE is_following=0 RETURNING id",
        params![profile.platform.key(), profile.handle, profile.handle.to_lowercase(), name, profile.url, notes, enabled],
        |row| row.get(0),
    ).optional()?;
    id.ok_or_else(|| "已关注该平台账号，请直接编辑".into())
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
    ) -> ImportResult<i64> {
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
            updated_ms=CAST(unixepoch('subsec') * 1000 AS INTEGER) WHERE id=?1 AND is_following=1",
            params![id, following, enabled],
        )?;
        if changed == 0 && following {
            return Err("该账号已不在关注名单中".into());
        }
        Ok(())
    }
}
