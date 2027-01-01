use crate::models::{
    runtime::Runtime,
    startup::{StartupAvailability, StartupEnv, StartupSettings, StartupState},
};
use crate::platforms::autostart;
use std::path::PathBuf;

pub fn recover_video_tasks(data: &std::path::Path) -> crate::models::ImportResult<()> {
    super::youtube::recover(data)?;
    super::bilibili::recover(data)
}

/// Shares only the exit signal with YouTube, not its scheduler or browser lock.
pub async fn run_bilibili_scheduler(data: &std::path::Path, batch: &super::archive::Batch) {
    let mut exiting = crate::platforms::ytd::ytd_exit_signal();
    loop {
        if *exiting.borrow() {
            return;
        }
        if let Err(error) = super::schedule::tick_bilibili(data, batch).await {
            batch.bilibili_changed(Some(error.to_string()));
        }
        tokio::select! {
            _ = exiting.wait_for(|exit| *exit) => return,
            _ = tokio::time::sleep(std::time::Duration::from_secs(5)) => (),
        }
    }
}

pub fn local_env(home: PathBuf, exe: Option<PathBuf>) -> StartupEnv {
    let xdg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    StartupEnv {
        autostart_dir: autostart_dir(home, xdg),
        exe,
    }
}

fn autostart_dir(home: PathBuf, xdg: Option<PathBuf>) -> PathBuf {
    xdg.filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.join(".config"))
        .join("autostart")
}

fn availability(runtime: Runtime) -> StartupAvailability {
    if !autostart::SUPPORTED {
        StartupAvailability::UnsupportedPlatform
    } else if runtime != Runtime::Release {
        StartupAvailability::NonReleaseRuntime
    } else {
        StartupAvailability::Available
    }
}

pub fn state(env: &StartupEnv, runtime: Runtime) -> Result<StartupState, String> {
    let availability = availability(runtime);
    let settings = if availability == StartupAvailability::Available {
        autostart::read(env)?
    } else {
        StartupSettings::default()
    };
    Ok(StartupState {
        availability,
        settings,
    })
}

pub fn update(
    env: &StartupEnv,
    runtime: Runtime,
    desired: StartupSettings,
) -> Result<StartupState, String> {
    match availability(runtime) {
        StartupAvailability::UnsupportedPlatform => return Err(autostart::UNSUPPORTED.into()),
        StartupAvailability::NonReleaseRuntime => {
            return Err("仅正式安装版支持修改开机自启动设置".into())
        }
        StartupAvailability::Available => (),
    }
    if desired.auto_start {
        autostart::enable(env, desired.start_minimized)?;
    } else if desired.start_minimized {
        return Err("请先开启开机自动启动，再设置启动时最小化到托盘".into());
    } else {
        autostart::disable(env)?;
    }
    state(env, runtime)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const OFF: StartupSettings = StartupSettings {
        auto_start: false,
        start_minimized: false,
    };
    const ON: StartupSettings = StartupSettings {
        auto_start: true,
        start_minimized: false,
    };
    const TRAY: StartupSettings = StartupSettings {
        auto_start: true,
        start_minimized: true,
    };

    #[test]
    fn startup_uses_only_absolute_config_home() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let config = root.path().join("custom");
        for xdg in [None, Some(PathBuf::new()), Some("relative".into())] {
            assert_eq!(
                autostart_dir(home.clone(), xdg),
                home.join(".config/autostart")
            );
        }
        assert_eq!(
            autostart_dir(home, Some(config.clone())),
            config.join("autostart")
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn startup_invalid_exec_preserves_previous_entry() {
        let root = tempfile::tempdir().unwrap();
        let mut env = StartupEnv::isolated(root.path().to_owned(), None);
        update(&env, Runtime::Release, TRAY).unwrap();
        let path = env.autostart_dir.join("social-desktop.desktop");
        let original = fs::read(&path).unwrap();
        env.exe = Some("/opt/bad\nHidden=true".into());
        assert!(update(&env, Runtime::Release, ON).is_err());
        assert_eq!(fs::read(path).unwrap(), original);
        assert_eq!(state(&env, Runtime::Release).unwrap().settings, TRAY);
    }

    #[test]
    fn startup_gates_before_io() {
        let root = tempfile::tempdir().unwrap();
        let env = StartupEnv::isolated(root.path().to_owned(), None);
        fs::write(&env.autostart_dir, "不可访问").unwrap();
        let invalid = StartupSettings {
            auto_start: false,
            start_minimized: true,
        };
        for runtime in [Runtime::Dev, Runtime::Test, Runtime::Release] {
            if cfg!(target_os = "linux") && runtime == Runtime::Release {
                assert!(update(&env, runtime, invalid)
                    .unwrap_err()
                    .contains("请先开启"));
                continue;
            }
            let expected = if cfg!(target_os = "linux") {
                StartupAvailability::NonReleaseRuntime
            } else {
                StartupAvailability::UnsupportedPlatform
            };
            assert_eq!(
                state(&env, runtime).unwrap(),
                StartupState {
                    availability: expected,
                    settings: OFF
                }
            );
            for desired in [OFF, ON, TRAY, invalid] {
                let message = update(&env, runtime, desired).unwrap_err();
                assert!(message.contains(if cfg!(target_os = "linux") {
                    "仅正式安装版"
                } else {
                    "暂不支持"
                }));
            }
        }
        assert_eq!(fs::read_to_string(&env.autostart_dir).unwrap(), "不可访问");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn startup_round_trip_and_atomic_replacement() {
        let root = tempfile::tempdir().unwrap();
        let env = StartupEnv::isolated(
            root.path().to_owned(),
            Some("/opt/Work Bench/social-desktop".into()),
        );
        let path = env.autostart_dir.join("social-desktop.desktop");
        let read = || state(&env, Runtime::Release).unwrap();
        assert_eq!(
            read(),
            StartupState {
                availability: StartupAvailability::Available,
                settings: OFF
            }
        );
        assert!(!env.autostart_dir.exists());
        for desired in [ON, TRAY, ON, TRAY, OFF, OFF] {
            let old = root.path().join("old");
            let previous = fs::read(&path).ok();
            if previous.is_some() {
                fs::hard_link(&path, &old).unwrap();
            }
            assert_eq!(
                update(&env, Runtime::Release, desired).unwrap().settings,
                desired
            );
            assert_eq!(read().settings, desired);
            if let Some(bytes) = previous {
                assert_eq!(fs::read(&old).unwrap(), bytes);
                fs::remove_file(old).unwrap();
            }
            assert_eq!(
                fs::read_dir(&env.autostart_dir).unwrap().count(),
                usize::from(desired.auto_start)
            );
            if desired.auto_start {
                let text = fs::read_to_string(&path).unwrap();
                let suffix = if desired.start_minimized {
                    " --minimized"
                } else {
                    ""
                };
                assert!(text.contains(&format!(
                    "Exec=\"/opt/Work Bench/social-desktop\" --runtime=release{suffix}\n"
                )));
                assert!(text.contains("X-GNOME-Autostart-enabled=true"));
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn startup_external_edits_and_exec_tokens() {
        let root = tempfile::tempdir().unwrap();
        let mut env = StartupEnv::isolated(root.path().to_owned(), None);
        let path = env.autostart_dir.join("social-desktop.desktop");
        fs::create_dir(&env.autostart_dir).unwrap();
        for (entry, expected) in [
            ("Exec=app --minimized\nHidden=TRUE", OFF),
            ("x-gnome-autostart-enabled=False", OFF),
            ("Exec=app \"--minimized\"\n[Other]\nHidden=true", TRAY),
            (
                "Exec=\"/opt/ --minimized /app\" --minimized=no\n[Other]\nExec=app --minimized",
                ON,
            ),
        ] {
            fs::write(&path, format!("[Desktop Entry]\n{entry}\n")).unwrap();
            assert_eq!(state(&env, Runtime::Release).unwrap().settings, expected);
            assert_eq!(update(&env, Runtime::Release, ON).unwrap().settings, ON);
            assert!(fs::read_to_string(&path)
                .unwrap()
                .contains("Exec=social-desktop --runtime=release\n"));
        }
        env.exe = Some(r#"/opt/a"b$`\% --minimized app"#.into());
        for desired in [ON, TRAY] {
            assert_eq!(
                update(&env, Runtime::Release, desired).unwrap().settings,
                desired
            );
            assert!(fs::read_to_string(&path)
                .unwrap()
                .contains(r#"Exec="/opt/a\\"b\\$\\`\\\\%% --minimized app" --runtime=release"#));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn startup_rejects_symlink_in_each_managed_component() {
        use std::os::unix::fs::symlink;
        for link in [
            "config",
            "config/autostart",
            "config/autostart/social-desktop.desktop",
        ] {
            let root = tempfile::tempdir().unwrap();
            let env = StartupEnv::isolated(root.path().join("config"), None);
            let link = root.path().join(link);
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            let target = root.path().join("target");
            symlink(&target, &link).unwrap();
            assert!(state(&env, Runtime::Release)
                .unwrap_err()
                .contains("符号链接"));
            for desired in [ON, OFF] {
                assert!(update(&env, Runtime::Release, desired)
                    .unwrap_err()
                    .contains("符号链接"));
            }
            assert!(link.is_symlink());
            assert!(!target.exists());
        }
    }
}
