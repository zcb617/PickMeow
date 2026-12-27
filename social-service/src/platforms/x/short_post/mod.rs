mod fxembed;
pub(crate) mod media;

use crate::models::{
    short_post::{FetchRequest, FetchResult, ShortPost},
    ImportResult,
};
use std::{future::Future, pin::Pin};

pub(crate) use fxembed::FxEmbedSource;

pub(crate) trait ShortPostSource: Send + Sync {
    fn fetch(
        &self,
        request: FetchRequest,
    ) -> Pin<Box<dyn Future<Output = ImportResult<FetchResult>> + Send + '_>>;
}

pub(crate) enum LinkedPost {
    Article,
    Short(Box<ShortPost>),
}
