use crate::models::window::WindowSettings;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    close_to_tray: bool,
    #[serde(default = "default_float_youtube_playback")]
    float_youtube_playback: bool,
}

fn default_float_youtube_playback() -> bool {
    WindowSettings::default().float_youtube_playback
}

fn checked_path(root: &Path) -> Result<PathBuf, String> {
    let path = root.join("window.json");
    for target in [root, path.as_path()] {
        match target.symlink_metadata() {
            Ok(meta) if meta.is_symlink() => return Err("窗口设置路径不能是符号链接".into()),
            Ok(meta)
                if (target == root && !meta.is_dir()) || (target == path && !meta.is_file()) =>
            {
                return Err("窗口设置路径类型不正确".into())
            }
            Ok(_) => (),
            Err(e) if e.kind() == ErrorKind::NotFound => (),
            Err(e) => return Err(format!("无法检查窗口设置路径：{e}")),
        }
    }
    Ok(path)
}

pub fn load(root: &Path) -> Result<WindowSettings, String> {
    let bytes = match fs::read(checked_path(root)?) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(WindowSettings::default()),
        Err(e) => return Err(format!("无法读取窗口设置：{e}")),
    };
    let stored: Stored = serde_json::from_slice(&bytes).map_err(|_| "窗口设置文件格式错误")?;
    Ok(WindowSettings {
        close_to_tray: stored.close_to_tray,
        float_youtube_playback: stored.float_youtube_playback,
    })
}

pub fn save(root: &Path, settings: WindowSettings) -> Result<(), String> {
    let path = checked_path(root)?;
    fs::create_dir_all(root).map_err(|e| format!("无法创建窗口设置目录：{e}"))?;
    let mut tmp = tempfile::NamedTempFile::new_in(root)
        .map_err(|e| format!("无法创建窗口设置临时文件：{e}"))?;
    let stored = Stored {
        close_to_tray: settings.close_to_tray,
        float_youtube_playback: settings.float_youtube_playback,
    };
    serde_json::to_writer(&mut tmp, &stored).map_err(|_| "无法写入窗口设置")?;
    tmp.as_file()
        .sync_all()
        .map_err(|e| format!("无法同步窗口设置：{e}"))?;
    tmp.persist(path)
        .map_err(|e| format!("无法保存窗口设置：{}", e.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_file_is_replaced_atomically_and_invalid_json_is_not_a_default() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("data");
        let file = root.join("window.json");
        assert_eq!(load(&root).unwrap(), WindowSettings::default());
        assert!(!root.exists());
        let custom = WindowSettings {
            close_to_tray: true,
            float_youtube_playback: false,
        };
        save(&root, custom).unwrap();
        assert_eq!(load(&root).unwrap(), custom);
        let previous = dir.path().join("previous");
        fs::hard_link(&file, &previous).unwrap();
        save(&root, WindowSettings::default()).unwrap();
        assert_eq!(
            fs::read_to_string(previous).unwrap(),
            r#"{"closeToTray":true,"floatYoutubePlayback":false}"#
        );
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            r#"{"closeToTray":false,"floatYoutubePlayback":true}"#
        );
        assert_eq!(load(&root).unwrap(), WindowSettings::default());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        fs::write(&file, r#"{"closeToTray":true}"#).unwrap();
        let legacy = load(&root).unwrap();
        assert!(legacy.close_to_tray);
        assert!(legacy.float_youtube_playback);
        for damaged in [
            "{",
            "{}",
            r#"{"closeToTray":null}"#,
            r#"{"closeToTray":"true"}"#,
            r#"{"closeToTray":true,"floatYoutubePlayback":null}"#,
            r#"{"closeToTray":false,"floatYoutubePlayback":1}"#,
        ] {
            fs::write(&file, damaged).unwrap();
            assert!(load(&root).is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), damaged);
        }
    }

    #[cfg(unix)]
    #[test]
    fn window_rejects_linked_directory_and_file_without_touching_target() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("data");
        let other = dir.path().join("other");
        let enabled = WindowSettings {
            close_to_tray: true,
            ..WindowSettings::default()
        };
        save(&other, enabled).unwrap();
        let check = || {
            assert!(load(&root).is_err());
            assert!(save(&root, WindowSettings::default()).is_err());
            assert_eq!(load(&other).unwrap(), enabled);
        };
        symlink(&other, &root).unwrap();
        check();
        fs::remove_file(&root).unwrap();
        fs::create_dir(&root).unwrap();
        symlink(other.join("window.json"), root.join("window.json")).unwrap();
        check();
    }
}
