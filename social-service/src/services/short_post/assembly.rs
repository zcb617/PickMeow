use super::ShortPostService;
use crate::{
    models::ImportResult,
    platforms::x::short_post::{FxEmbedSource, LinkedPost},
};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct CollectionSource(FxEmbedSource);

impl Default for CollectionSource {
    fn default() -> Self {
        Self(FxEmbedSource::new())
    }
}

impl CollectionSource {
    #[cfg(any(test, debug_assertions, feature = "test-support"))]
    pub fn with_loopback_fixture(port: std::num::NonZeroU16) -> Self {
        Self(FxEmbedSource::with_loopback_fixture(port))
    }

    pub(in crate::services) fn service(&self, data: &Path) -> ShortPostService {
        ShortPostService::new(data.to_path_buf(), Box::new(self.0.clone()))
    }

    pub(in crate::services) async fn lookup_link(
        &self,
        handle: &str,
        id: &str,
    ) -> ImportResult<LinkedPost> {
        self.0.lookup(handle, id).await
    }
}

pub fn create(data_dir: PathBuf) -> ShortPostService {
    CollectionSource::default().service(&data_dir)
}
