mod assembly;
mod batch;
mod library;

use crate::{
    models::{
        batch::TaskStatus,
        browser::Settings,
        short_post::{FetchRequest, FetchResult, FetchScope},
        ImportResult,
    },
    platforms::x::short_post::{self as sources, ShortPostSource},
    services::{account::require_collectable, browser},
};
use std::path::PathBuf;

pub use assembly::{create, CollectionSource, PostSourceConfig};
#[cfg(any(test, feature = "test-support"))]
pub use batch::prepare;
pub(super) use batch::{
    archive_link, manual_lease, prepare_authors, prepare_scheduled, try_lease, Lease, Prepared,
};
pub use batch::{details, history, recover};
pub use library::{list_posts, read_media, set_favorite};

pub fn shutdown_x_post_jobs() -> bool {
    sources::shutdown_x_post_jobs()
}

pub struct ShortPostService {
    data_dir: PathBuf,
    source: Box<dyn ShortPostSource>,
    browser: Option<Settings>,
}

impl ShortPostService {
    pub(crate) fn new(data_dir: PathBuf, source: Box<dyn ShortPostSource>) -> Self {
        Self {
            data_dir,
            source,
            browser: None,
        }
    }

    pub(super) async fn run_batch(
        &self,
        prepare: impl FnOnce() -> ImportResult<Option<Prepared>>,
        waiting: impl Fn(bool),
        changed: impl Fn(),
    ) -> ImportResult<Option<TaskStatus>> {
        let _browser = if let Some(settings) = &self.browser {
            Some(
                browser::acquire_reported(
                    settings,
                    || true,
                    |status| {
                        waiting(status);
                        true
                    },
                )
                .await?,
            )
        } else {
            None
        };
        match prepare()? {
            Some(task) => batch::execute_with_source(&self.data_dir, task, self, changed)
                .await
                .map(Some),
            None => Ok(None),
        }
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
