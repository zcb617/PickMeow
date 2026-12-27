use crate::{
    db,
    models::{api::ApiServiceConfig, ImportResult},
};
use rusqlite::{params, OptionalExtension};
use std::path::Path;

pub fn load(data: &Path) -> ImportResult<ApiServiceConfig> {
    Ok(db::open(data)?
        .query_row(
            "SELECT enabled,host,port,token FROM api_service_config WHERE id=1",
            [],
            |r| {
                Ok(ApiServiceConfig {
                    enabled: r.get(0)?,
                    host: r.get(1)?,
                    port: r.get(2)?,
                    token: r.get(3)?,
                })
            },
        )
        .optional()?
        .unwrap_or_default())
}
pub fn save(data: &Path, c: &ApiServiceConfig) -> ImportResult<()> {
    db::open(data)?.execute(
        "INSERT INTO api_service_config(id,enabled,host,port,token,updated_ms) VALUES(1,?,?,?,?,?)
         ON CONFLICT(id) DO UPDATE SET enabled=excluded.enabled,host=excluded.host,
            port=excluded.port,token=excluded.token,updated_ms=excluded.updated_ms",
        params![
            c.enabled,
            c.host,
            c.port,
            c.token,
            chrono::Utc::now().timestamp_millis()
        ],
    )?;
    Ok(())
}
