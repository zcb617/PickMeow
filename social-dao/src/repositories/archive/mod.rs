pub mod external;
pub mod files;
pub mod history;
pub mod metrics;
mod parse;
pub mod repair;
mod search;
mod store;
pub mod sync;
mod video;
use crate::{
    db,
    models::{
        archive::{Article, ArticleVersion, Row, SearchHit},
        ImportResult,
    },
};
use rusqlite::{Connection, OptionalExtension};
use std::path::Path;
pub use store::Action;
pub use video::{video_file_exists, VideoFile};

pub struct Library(Connection);
impl Library {
    pub fn open_readonly(data: &Path) -> ImportResult<Self> {
        Ok(Self(Connection::open_with_flags(
            data.join("library.sqlite"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?))
    }
    pub fn open(data: &Path) -> ImportResult<Self> {
        Ok(Self(db::open(data)?))
    }
    pub fn list(&self, data: &Path) -> ImportResult<Vec<Row>> {
        Ok(store::list(&self.0, data)?)
    }
    pub fn search(&self, query: &str) -> ImportResult<Vec<SearchHit>> {
        Ok(search::search(&self.0, query)?)
    }
    pub fn set_favorite(&self, id: &str, enabled: bool) -> ImportResult<()> {
        Ok(store::set_favorite(&self.0, id, enabled)?)
    }
    pub fn source_url(&self, id: &str) -> ImportResult<String> {
        store::source_url(&self.0, id)
    }
    pub fn detail(&self, id: &str) -> ImportResult<Article> {
        Ok(store::detail(&self.0, id)?)
    }
    pub fn find(&self, id: &str) -> ImportResult<Option<Article>> {
        Ok(store::detail(&self.0, id).optional()?)
    }
    pub fn cover(&self, id: &str) -> ImportResult<Option<Vec<u8>>> {
        store::cover(&self.0, id)
    }
    pub fn media(&self, id: &str, position: i64) -> ImportResult<Vec<u8>> {
        store::media(&self.0, id, position)
    }
    pub fn versions(&self, data: &Path, id: &str) -> ImportResult<Vec<ArticleVersion>> {
        store::versions(&self.0, data, id)
    }
    pub fn version_detail(&self, id: &str, version_id: i64) -> ImportResult<Article> {
        store::version_detail(&self.0, id, version_id)
    }
    pub fn version_cover(&self, id: &str, version_id: i64) -> ImportResult<Option<Vec<u8>>> {
        store::version_cover(&self.0, id, version_id)
    }
    pub fn version_media(&self, id: &str, version_id: i64, position: i64) -> ImportResult<Vec<u8>> {
        store::version_media(&self.0, id, version_id, position)
    }
    pub fn video(
        &self,
        id: &str,
        version_id: Option<i64>,
        position: i64,
    ) -> ImportResult<VideoFile> {
        video::open(&self.0, id, version_id, position)
    }
    pub fn import(
        &mut self,
        root: &Path,
        relative: &str,
    ) -> ImportResult<(Action, Option<&'static str>)> {
        let (article, snapshot) = parse::parse(root, relative)?;
        store::save(&mut self.0, article, snapshot)
    }
}
#[cfg(feature = "test-support")]
pub mod test_support {
    pub use super::{
        parse::{parse, safe_path},
        store::save,
    };
}
