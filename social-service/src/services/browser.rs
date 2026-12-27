use crate::{
    models::{
        browser::{Browser, Settings},
        schedule::{CollectionKind, Schedule},
        ImportResult,
    },
    platforms::browser,
    repositories::browser as settings,
};
use std::path::Path;

pub fn load(dir: &Path) -> ImportResult<Settings> {
    settings::load(dir)
}

pub async fn test(settings: Settings, port_file: Option<&Path>) -> Result<String, &'static str> {
    browser::test(settings, port_file).await
}

pub fn open_project_home() -> std::io::Result<()> {
    browser::open("https://github.com/zcb617/PickMeow")
}

pub(super) fn configuration(dir: &Path) -> ImportResult<(Settings, Schedule)> {
    settings::configuration(dir)
}

pub(super) fn normalize_collection_scope(scope: &mut Vec<CollectionKind>) -> ImportResult<()> {
    if scope.is_empty() {
        return Err("请至少选择一种采集范围".into());
    }
    scope.sort_unstable();
    scope.dedup();
    Ok(())
}

pub(super) fn update_schedule(
    dir: &Path,
    change: impl FnOnce(&Settings, &mut Schedule) -> ImportResult<bool>,
) -> ImportResult<bool> {
    settings::update(dir, |settings, schedule| change(settings, schedule))
}

pub(super) fn save_configuration(
    dir: &Path,
    settings: Settings,
    apply_plan: impl FnOnce(&mut Schedule),
) -> ImportResult<()> {
    browser::validate_endpoint(&settings.local_url).map_err(|e| format!("日常浏览器：{e}"))?;
    if settings.active == Browser::Docker || !settings.docker_url.is_empty() {
        browser::validate_endpoint(&settings.docker_url)
            .map_err(|e| format!("Docker 浏览器：{e}"))?;
    }
    settings::update(dir, |current, schedule| {
        *current = settings;
        apply_plan(schedule);
        Ok(true)
    })?;
    Ok(())
}
