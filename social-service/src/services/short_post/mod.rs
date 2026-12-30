mod assembly;
mod batch;
mod library;

use crate::{
    models::{
        short_post::{FetchRequest, FetchResult, FetchScope},
        ImportResult,
    },
    platforms::x::short_post::{self as sources, ShortPostSource},
    services::account::require_collectable,
};
use std::path::PathBuf;

pub use assembly::{create, CollectionSource, PostSourceConfig};
#[cfg(any(test, feature = "test-support"))]
pub use batch::prepare;
pub(super) use batch::{
    archive_link, execute_with_source, prepare_authors, prepare_scheduled, try_lease, Prepared,
};
pub use batch::{details, history, recover};
pub use library::{list_posts, read_media, set_favorite};

pub fn shutdown_x_post_jobs() -> bool {
    sources::shutdown_x_post_jobs()
}

pub struct ShortPostService {
    data_dir: PathBuf,
    source: Box<dyn ShortPostSource>,
}

impl ShortPostService {
    pub(crate) fn new(data_dir: PathBuf, source: Box<dyn ShortPostSource>) -> Self {
        Self { data_dir, source }
    }

    pub async fn collect(&self, handle: &str, scope: FetchScope) -> ImportResult<FetchResult> {
        let account = require_collectable(&self.data_dir, handle)?;
        self.source
            .fetch(FetchRequest {
                handle: account.profile.handle,
                scope,
            })
            .await
    }
}

#[cfg(test)]
mod tests;
