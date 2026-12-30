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
        let defaults = WindowSettings::default();
        let custom = WindowSettings {
            close_to_tray: true,
            float_youtube_playback: false,
        };
        assert_eq!(load(&first).unwrap(), defaults);
        assert_eq!(save(&first, custom).unwrap(), custom);
        assert_eq!(load(&first).unwrap(), custom);
        assert_eq!(load(&second).unwrap(), defaults);
        assert_eq!(load(&release).unwrap(), defaults);
        save(&second, custom).unwrap();
        assert_eq!(save(&first, defaults).unwrap(), defaults);
        assert_eq!(load(&first).unwrap(), defaults);
        assert_eq!(load(&second).unwrap(), custom);
        assert!(!release.exists());
    }
}
