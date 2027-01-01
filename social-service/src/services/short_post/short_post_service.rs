use super::{Lease, LinkedPost, Prepared};
use crate::models::{
    api::{self, QueryResult},
    batch::TaskStatus,
    short_post::{ArchivedShortPost, AuthorRecord, FetchResult, FetchScope, ShortPost, Task},
    ImportResult,
};
use std::{
    future::Future,
    num::NonZeroU32,
    ops::RangeInclusive,
    path::{Path, PathBuf},
};

pub trait ShortPostService: Send + Sync {
    /// Pure local read queries; invalid input is 400, missing post/image is 404.
    fn query_short_posts(
        &self,
        data: &Path,
        query: api::ShortPostQuery,
    ) -> QueryResult<api::ShortPostPage>;
    fn short_post_detail(&self, data: &Path, id: &str) -> QueryResult<api::ShortPostDetail>;
    fn short_post_image(
        &self,
        data: &Path,
        id: &str,
        position: i64,
    ) -> QueryResult<api::ShortPostImage>;
    fn collect(
        &self,
        handle: &str,
        scope: FetchScope,
    ) -> impl Future<Output = ImportResult<FetchResult>>;
    fn list_posts(&self, data: &Path) -> ImportResult<Vec<ArchivedShortPost>>;
    fn set_favorite(&self, data: &Path, id: &str, enabled: bool) -> ImportResult<()>;
    fn read_media(
        &self,
        data: PathBuf,
        id: String,
        depth: u32,
        position: u32,
        preview: bool,
    ) -> impl Future<Output = ImportResult<Vec<u8>>> + Send;
    fn history(&self, data: &Path, latest_only: bool) -> ImportResult<Vec<Task>>;
    fn details(&self, data: &Path, id: i64) -> ImportResult<Vec<AuthorRecord>>;
    fn screenshot(&self, data: &Path, id: i64, handle: &str) -> ImportResult<Vec<u8>>;
    fn recover(&self, data: &Path) -> ImportResult<()>;
    fn shutdown_x_post_jobs(&self) -> bool;
    fn run_batch(
        &self,
        prepare: impl FnOnce() -> ImportResult<Option<Prepared>>,
        waiting: impl Fn(bool),
        changed: impl Fn(),
    ) -> impl Future<Output = ImportResult<Option<TaskStatus>>>;
    fn prepare_authors(
        &self,
        data: &Path,
        lease: Lease,
        specified: Option<&[String]>,
        window: RangeInclusive<i64>,
    ) -> ImportResult<Prepared>;
    fn prepare_scheduled(
        &self,
        data: &Path,
        lease: Lease,
        from_ms: i64,
        to_ms: i64,
        batch_size: NonZeroU32,
    ) -> ImportResult<Option<Prepared>>;
    fn archive_link(
        &self,
        data: &Path,
        handle: &str,
        post: Box<ShortPost>,
        changed: impl Fn(),
    ) -> impl Future<Output = ImportResult<(bool, Option<String>)>>;
    fn lookup_link(&self, handle: &str, id: &str)
        -> impl Future<Output = ImportResult<LinkedPost>>;
}
