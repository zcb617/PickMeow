mod fxembed;
pub(crate) mod media;
mod xbrowser;

use crate::models::{
    short_post::{FetchRequest, FetchResult, ShortPost},
    ImportResult,
};
use std::{future::Future, pin::Pin};

pub(crate) use fxembed::FxEmbedSource;
pub(crate) use xbrowser::shutdown_x_post_jobs;
#[cfg(test)]
pub(crate) use xbrowser::tests as xbrowser_fixture;
pub(crate) use xbrowser::XBrowserSource;

pub(crate) trait ShortPostSource: Send + Sync {
    fn fetch(
        &self,
        request: FetchRequest,
    ) -> Pin<Box<dyn Future<Output = ImportResult<FetchResult>> + Send + '_>>;

    fn fetch_with_capture<'a>(
        &'a self,
        request: FetchRequest,
        _image: &'a mut Option<Vec<u8>>,
    ) -> Pin<Box<dyn Future<Output = ImportResult<FetchResult>> + Send + 'a>> {
        self.fetch(request)
    }
}

pub(crate) enum LinkedPost {
    Article,
    Short(Box<ShortPost>),
}
