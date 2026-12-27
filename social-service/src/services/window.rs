use crate::{models::window::WindowSettings, repositories::window};
use std::path::Path;

pub fn load(data_root: &Path) -> Result<WindowSettings, String> {
    window::load(data_root)
}

pub fn save(data_root: &Path, settings: WindowSettings) -> Result<WindowSettings, String> {
    window::save(data_root, settings)?;
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_settings_are_isolated_by_data_root() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("first/app/desktop/.local/data");
        let second = root.path().join("second/app/desktop/.local/data");
        let release = root.path().join("release");
        let off = WindowSettings::default();
        let on = WindowSettings {
            close_to_tray: true,
        };
        assert_eq!(load(&first).unwrap(), off);
        assert_eq!(save(&first, on).unwrap(), on);
        assert_eq!(load(&first).unwrap(), on);
        assert_eq!(load(&second).unwrap(), off);
        assert_eq!(load(&release).unwrap(), off);
        save(&second, on).unwrap();
        assert_eq!(save(&first, off).unwrap(), off);
        assert_eq!(load(&first).unwrap(), off);
        assert_eq!(load(&second).unwrap(), on);
        assert!(!release.exists());
    }
}
