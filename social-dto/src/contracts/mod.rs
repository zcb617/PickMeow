//! IPC-only data projections. No Service, storage, platform or Tauri dependencies.
pub mod about;
mod account;
pub mod api;
pub mod article_video;
mod author;
mod batch;
pub mod bilibili;
pub mod collection;
mod library;
mod media;
mod metrics;
mod response;
mod safe_integer;
pub mod startup;
pub mod sync_settings;
pub mod window;
pub mod youtube;

pub use account::FollowDto;
pub use author::{AuthorProgressDto, AuthorReportDto};
pub use batch::{BatchAttempt, BatchEvent, BatchHistory};
mod short_post;
pub use library::{
    ArticleDto, ArticleRow, ArticleVersionDto, ImportProgress, ImportReport, ResyncResultDto,
    SearchHitDto,
};
pub use media::{BatchMediaProgress, BatchMediaResult, MediaRepairDto, RepairProgressDto};
pub use metrics::MetricHistory;
pub use response::{ApiResponse, CommandResult};
pub use safe_integer::JsInteger;
pub use short_post::{PostAuthorRecordDto, PostTaskDto, ReplyListDto, ShortPostDto};
