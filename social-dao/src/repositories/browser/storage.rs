use super::{configuration, ImportResult, Schedule, Settings, Stored};
use std::{fs, path::Path};

// The stable lock file also serializes two instances racing to claim a slot.
// Nothing holds the lock during collection or a user pause.
pub fn update(
    dir: &Path,
    change: impl FnOnce(&mut Settings, &mut Schedule) -> ImportResult<bool>,
) -> ImportResult<bool> {
    fs::create_dir_all(dir)?;
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("schedule.lock"))?;
    lock.lock()?;
    let (mut settings, mut schedule) = configuration(dir)?;
    if !change(&mut settings, &mut schedule)? {
        return Ok(false);
    }
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    let stored = Stored {
        settings,
        schedule: Some(schedule),
        container: String::new(),
    };
    serde_json::to_writer(&mut tmp, &stored)?;
    tmp.as_file().sync_all()?;
    tmp.persist(dir.join("browser.json"))?;
    Ok(true)
}
