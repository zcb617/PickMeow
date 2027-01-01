use super::{short_post_service_impl::ShortPostServiceImpl, ShortPostService};
use crate::{
    models::{browser::Settings, schedule::PostCollector},
    platforms::x::short_post::fxembed::FxEmbedClient,
};
use std::path::{Path, PathBuf};

pub struct PostSourceConfig {
    pub(in crate::services) collector: PostCollector,
    pub(in crate::services) settings: Settings,
}

#[derive(Clone)]
pub struct CollectionSource(FxEmbedClient);

impl Default for CollectionSource {
    fn default() -> Self {
        Self(FxEmbedClient::new())
    }
}

impl CollectionSource {
    #[cfg(any(test, debug_assertions, feature = "test-support"))]
    pub fn with_loopback_fixture(port: std::num::NonZeroU16) -> Self {
        Self(FxEmbedClient::with_loopback_fixture(port))
    }

    pub(in crate::services) fn service(
        self,
        data: &Path,
        config: Option<PostSourceConfig>,
        port_file: Option<&Path>,
    ) -> impl ShortPostService {
        let mut service = ShortPostServiceImpl {
            data_dir: Some(data.to_path_buf()),
            http: Some(self.0),
            ..Default::default()
        };
        if let Some(PostSourceConfig {
            collector: PostCollector::XBrowser,
            settings,
        }) = config
        {
            service.browser = Some(settings);
            service.port_file = port_file.map(Path::to_path_buf);
        }
        service
    }
}

pub fn create(data_dir: PathBuf) -> impl ShortPostService {
    ShortPostServiceImpl {
        data_dir: Some(data_dir),
        http: Some(FxEmbedClient::new()),
        ..Default::default()
    }
}
