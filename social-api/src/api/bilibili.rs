//! Shared REST/MCP projections. Only collected parts are searchable/readable.
use serde::{Deserialize, Serialize};
use social_dto::contracts::bilibili::{BilibiliCollectedDetailDto, BilibiliCollectedPartDto};
use social_model::models::{
    api::{QueryError, QueryResult},
    bilibili::{ListQuery, Sort},
};
use social_service::services::bilibili;
use std::path::Path;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ReadQuery {
    keyword: Option<String>,
    channel_id: Option<String>,
    from_date: Option<String>,
    to_date: Option<String>,
    sort: Option<Sort>,
    offset: Option<u32>,
    limit: Option<u32>,
}
#[derive(Serialize)]
pub(super) struct Page {
    limit: Option<u32>,
    offset: u32,
    items: Vec<BilibiliCollectedPartDto>,
}

pub(super) fn list(data: &Path, query: ReadQuery) -> QueryResult<Page> {
    if query.limit == Some(0) {
        return Err(QueryError::Invalid("limit 必须为正整数"));
    }
    let query = ListQuery {
        keyword: query.keyword,
        channel_id: query.channel_id,
        from_date: query.from_date,
        to_date: query.to_date,
        sort: query.sort.unwrap_or_default(),
        offset: query.offset.unwrap_or_default(),
        limit: query.limit,
        favorites_only: false,
    };
    let videos = bilibili::list(data, &query)
        .map_err(|_| QueryError::Unavailable("无法检索已归档的 B 站逐字稿"))?;
    Ok(Page {
        limit: query.limit,
        offset: query.offset,
        items: videos
            .into_iter()
            .map(TryInto::try_into)
            .collect::<Result<_, _>>()
            .map_err(|_| QueryError::Internal)?,
    })
}

pub(super) fn detail(data: &Path, id: &str) -> QueryResult<BilibiliCollectedDetailDto> {
    bilibili::detail(data, id)
        .map_err(|e| {
            if e.downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            {
                QueryError::MediaNotFound("未找到已归档的 B 站逐字稿")
            } else {
                QueryError::Unavailable("无法读取指定 B 站视频的已归档逐字稿")
            }
        })?
        .try_into()
        .map_err(|_| QueryError::Internal)
}
