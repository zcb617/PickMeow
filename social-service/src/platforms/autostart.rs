use crate::models::startup::{StartupEnv, StartupSettings};

pub(crate) const SUPPORTED: bool = cfg!(target_os = "linux");
pub(crate) const UNSUPPORTED: &str = "当前系统暂不支持开机自启动设置";

#[cfg(not(target_os = "linux"))]
pub(crate) fn read(_: &StartupEnv) -> Result<StartupSettings, String> {
    Err(UNSUPPORTED.into())
}
#[cfg(not(target_os = "linux"))]
pub(crate) fn enable(_: &StartupEnv, _: bool) -> Result<(), String> {
    Err(UNSUPPORTED.into())
}
#[cfg(not(target_os = "linux"))]
pub(crate) fn disable(_: &StartupEnv) -> Result<(), String> {
    Err(UNSUPPORTED.into())
}

#[cfg(target_os = "linux")]
pub(crate) use linux::{disable, enable, read};

#[cfg(target_os = "linux")]
mod linux {
    use super::{StartupEnv, StartupSettings};
    use std::fs::{self, File};
    use std::io::{ErrorKind, Write};
    use std::path::{Component, Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    fn checked_path(env: &StartupEnv) -> Result<PathBuf, String> {
        let path = env.autostart_dir.join("social-desktop.desktop");
        let mut current = PathBuf::new();
        for part in path.components() {
            if matches!(part, Component::ParentDir) {
                return Err("自启动路径不能包含上级目录".into());
            }
            current.push(part);
            match fs::symlink_metadata(&current) {
                Ok(meta) if meta.is_symlink() => return Err("自启动路径不能是符号链接".into()),
                Ok(meta) if current == path && !meta.is_file() => {
                    return Err("自启动项不是普通文件".into())
                }
                Ok(_) => (),
                Err(e) if e.kind() == ErrorKind::NotFound => (),
                Err(e) => return Err(format!("无法检查自启动路径：{e}")),
            }
        }
        Ok(path)
    }

    pub(crate) fn read(env: &StartupEnv) -> Result<StartupSettings, String> {
        let text = match fs::read_to_string(checked_path(env)?) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(StartupSettings::default()),
            Err(e) => return Err(format!("无法读取自启动项：{e}")),
        };
        let mut entry = false;
        let mut start_minimized = false;
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                entry = line == "[Desktop Entry]";
            } else if entry {
                let Some((key, value)) = line.split_once('=') else {
                    continue;
                };
                let (key, value) = (key.trim(), value.trim());
                if (key.eq_ignore_ascii_case("Hidden") && value.eq_ignore_ascii_case("true"))
                    || (key.eq_ignore_ascii_case("X-GNOME-Autostart-enabled")
                        && value.eq_ignore_ascii_case("false"))
                {
                    return Ok(StartupSettings::default());
                }
                if key == "Exec" {
                    start_minimized = has_minimized_arg(value);
                }
            }
        }
        Ok(StartupSettings {
            auto_start: true,
            start_minimized,
        })
    }

    // Desktop Entry 字符串转义先于 Exec 分词；引号内的空格不能拆开可执行路径。
    fn has_minimized_arg(exec: &str) -> bool {
        let mut chars = exec.chars().peekable();
        let mut word = String::new();
        let (mut quoted, mut escaped, mut program_seen) = (false, false, false);
        while let Some(mut ch) = chars.next() {
            if ch == '\\' {
                if let Some(decoded) = match chars.peek() {
                    Some('\\') => Some('\\'),
                    Some('s') => Some(' '),
                    Some('t') => Some('\t'),
                    Some('n') => Some('\n'),
                    Some('r') => Some('\r'),
                    _ => None,
                } {
                    chars.next();
                    ch = decoded;
                }
            }
            if escaped {
                word.push(ch);
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                quoted = !quoted;
            } else if !quoted && ch.is_ascii_whitespace() {
                if program_seen && word == "--minimized" {
                    return true;
                }
                program_seen |= !word.is_empty();
                word.clear();
            } else {
                word.push(ch);
            }
        }
        program_seen && !quoted && !escaped && word == "--minimized"
    }

    fn executable(path: Option<&Path>) -> Result<String, String> {
        let Some(path) = path else {
            return Ok("social-desktop".into());
        };
        let raw = path
            .to_str()
            .filter(|s| !s.contains(['\n', '\r', '\0', '=']))
            .ok_or("自启动程序路径无法表示为桌面启动命令")?;
        if raw
            .chars()
            .all(|ch| ch.is_alphanumeric() || "/._-".contains(ch))
        {
            return Ok(raw.to_owned());
        }
        // Exec 双引号内先转义特殊字符，再将反斜杠按 Desktop Entry 字符串规则加倍。
        let mut quoted = String::from("\"");
        for ch in raw.chars() {
            match ch {
                '\\' => quoted.push_str(r"\\\\"),
                '"' | '`' | '$' => {
                    quoted.push_str(r"\\");
                    quoted.push(ch);
                }
                '%' => quoted.push_str("%%"),
                '\t' => quoted.push_str(r"\t"),
                _ => quoted.push(ch),
            }
        }
        quoted.push('"');
        Ok(quoted)
    }

    pub(crate) fn enable(env: &StartupEnv, minimized: bool) -> Result<(), String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = checked_path(env)?;
        let exe = executable(env.exe.as_deref())?;
        let extra = if minimized { " --minimized" } else { "" };
        let content = format!("[Desktop Entry]\nType=Application\nName=拾喵\nExec={exe} --runtime=release{extra}\nIcon=social-desktop\nStartupWMClass=social-desktop\nTerminal=false\nCategories=Office;\nX-GNOME-Autostart-enabled=true\n");
        fs::create_dir_all(&env.autostart_dir).map_err(|e| format!("无法创建自启动目录：{e}"))?;
        let tmp = env.autostart_dir.join(format!(
            ".social-desktop.{}.{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file =
            File::create_new(&tmp).map_err(|e| format!("无法创建自启动临时文件：{e}"))?;
        let result = file
            .write_all(content.as_bytes())
            .and_then(|_| file.sync_all())
            .and_then(|_| fs::rename(&tmp, path));
        if let Err(e) = result {
            let _ = fs::remove_file(tmp);
            return Err(format!("无法保存自启动项：{e}"));
        }
        Ok(())
    }

    pub(crate) fn disable(env: &StartupEnv) -> Result<(), String> {
        match fs::remove_file(checked_path(env)?) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("无法删除自启动项：{e}")),
        }
    }
}
