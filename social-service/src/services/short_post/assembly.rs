use super::ShortPostService;
use crate::{
    models::{browser::Settings, schedule::PostCollector, ImportResult},
    platforms::x::short_post::{FxEmbedSource, LinkedPost, XBrowserSource},
};
use std::path::{Path, PathBuf};

pub struct PostSourceConfig {
    pub(in crate::services) collector: PostCollector,
    pub(in crate::services) settings: Settings,
}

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

    pub(in crate::services) fn service(
        &self,
        data: &Path,
        config: PostSourceConfig,
        port_file: Option<&Path>,
    ) -> ShortPostService {
        match config.collector {
            PostCollector::FxEmbed => {
                ShortPostService::new(data.to_path_buf(), Box::new(self.0.clone()))
            }
            PostCollector::XBrowser => ShortPostService {
                data_dir: data.to_path_buf(),
                source: Box::new(XBrowserSource::new(
                    config.settings.clone(),
                    port_file.map(Path::to_path_buf),
                )),
                browser: Some(config.settings),
            },
        }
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
    ShortPostService::new(data_dir, Box::new(FxEmbedSource::new()))
}
