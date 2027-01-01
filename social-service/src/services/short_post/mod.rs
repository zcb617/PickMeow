mod assembly;
mod batch;
mod external;
mod library;
mod short_post_service;
mod short_post_service_impl;

pub use crate::platforms::x::short_post::LinkedPost;
pub use assembly::{create, CollectionSource, PostSourceConfig};
pub(super) use batch::manual_lease;
#[cfg(any(test, feature = "test-support"))]
pub use batch::prepare;
pub use batch::{try_lease, Lease, Prepared};
pub use short_post_service::ShortPostService;

/// 用于显式传入数据目录的业务方法及退出清理。
/// collect、run_batch 和 lookup_link 使用 create 或 CollectionSource::service 组装的实例。
pub fn short_post_service() -> impl ShortPostService {
    short_post_service_impl::ShortPostServiceImpl::default()
}

#[cfg(test)]
mod tests;
