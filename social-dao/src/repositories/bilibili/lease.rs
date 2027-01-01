use crate::models::ImportResult;
use std::{
    fs::{self, File, TryLockError},
    path::Path,
};
pub struct Lease {
    _file: File,
}

/// Channel and link collection share one lease. Manual metric updates run independently.
pub fn lease(data: &Path) -> ImportResult<Option<Lease>> {
    lock(data, "bilibili.lock")
}

pub fn metrics_lease(data: &Path) -> ImportResult<Option<Lease>> {
    lock(data, "bilibili-metrics.lock")
}

fn lock(data: &Path, name: &str) -> ImportResult<Option<Lease>> {
    fs::create_dir_all(data)?;
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(data.join(name))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(Lease { _file: file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}
