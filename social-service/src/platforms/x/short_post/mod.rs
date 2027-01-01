pub(crate) mod fxembed;
pub(crate) mod media;
pub(crate) mod xbrowser;

use crate::models::short_post::ShortPost;
pub(crate) use xbrowser::shutdown_x_post_jobs;
#[cfg(test)]
pub(crate) use xbrowser::tests as xbrowser_fixture;

pub enum LinkedPost {
    Article,
    Short(Box<ShortPost>),
}
