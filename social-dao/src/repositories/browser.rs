mod storage;

use crate::models::{browser::Settings, schedule::Schedule, ImportResult};
use serde::{Deserialize, Serialize};
use std::{fs, io::ErrorKind, path::Path};

pub use storage::update;

#[derive(Serialize, Deserialize)]
struct Stored<S> {
    #[serde(flatten)]
    settings: Settings,
    schedule: Option<S>,
    #[serde(default, skip_serializing)]
    container: String,
}

fn read<S: serde::de::DeserializeOwned>(dir: &Path) -> ImportResult<Stored<S>> {
    let mut stored: Stored<S> = match fs::read(dir.join("browser.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(err) if err.kind() == ErrorKind::NotFound => Stored {
            settings: Settings::default(),
            schedule: None,
            container: String::new(),
        },
        Err(err) => return Err(err.into()),
    };
    // A legacy container's loopback may point to another browser on the host.
    if !stored.container.is_empty() {
        stored.settings.docker_url.clear();
    }
    Ok(stored)
}

pub fn readable_file(path: &Path) -> bool {
    path.is_absolute() && path.is_file() && fs::File::open(path).is_ok()
}

pub fn load(dir: &Path) -> ImportResult<Settings> {
    Ok(read::<serde::de::IgnoredAny>(dir)?.settings)
}

pub fn configuration(dir: &Path) -> ImportResult<(Settings, Schedule)> {
    let stored = read::<Schedule>(dir)?;
    // The first combined save or slot claim supersedes the separate draft file.
    let schedule = match stored.schedule {
        Some(schedule) => schedule,
        None => match fs::read(dir.join("schedule.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(err) if err.kind() == ErrorKind::NotFound => Schedule::default(),
            Err(err) => return Err(err.into()),
        },
    };
    Ok((stored.settings, schedule))
}
