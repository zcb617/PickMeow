use social_dto::contracts::api::{ShortPostDetailDto, ShortPostPageDto, ShortPostQuery};
use social_model::models::api::{QueryResult, ShortPostImage};
use social_service::services::short_post::{short_post_service, ShortPostService};
use std::path::Path;

pub(super) fn list(data: &Path, q: ShortPostQuery) -> QueryResult<ShortPostPageDto> {
    short_post_service().query_short_posts(data, q)
}
pub(super) fn detail(data: &Path, id: &str) -> QueryResult<ShortPostDetailDto> {
    short_post_service().short_post_detail(data, id)
}
pub(super) fn image(data: &Path, id: &str, position: i64) -> QueryResult<ShortPostImage> {
    short_post_service().short_post_image(data, id, position)
}
