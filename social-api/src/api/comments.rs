use social_dto::contracts::api::{CommentPageDto, CommentQuery};
use social_model::models::api::QueryResult;
use social_service::services::replies;
use std::path::Path;

pub(super) fn list(data: &Path, q: CommentQuery) -> QueryResult<CommentPageDto> {
    replies::query_comments(data, q)
}
