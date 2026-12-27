//! Linux packaged builds use the same loopback origin model as dev and WebDriver.
use std::{
    env,
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

pub struct WebServer(Child);

impl Drop for WebServer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

// A desktop menu launch does not source the user's nvm shell profile.
fn node() -> io::Result<PathBuf> {
    let mut candidates = vec![PathBuf::from("node")];
    let nvm = env::var_os("NVM_DIR")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".nvm")));
    if let Some(dir) = nvm {
        let mut versions: Vec<_> = std::fs::read_dir(dir.join("versions/node"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path().join("bin/node"))
            .collect();
        versions.sort();
        candidates.extend(versions.into_iter().rev());
    }
    candidates
        .into_iter()
        .find(|path| {
            Command::new(path)
                .arg("--version")
                .env_remove("NODE_OPTIONS")
                .output()
                .is_ok_and(|out| {
                    out.status.success() && compatible(&String::from_utf8_lossy(&out.stdout))
                })
        })
        .ok_or_else(|| io::Error::other("请安装 Node.js 20.19+（20 系列）或 22.12 及以上版本"))
}

fn compatible(version: &str) -> bool {
    let mut parts = version
        .trim()
        .trim_start_matches('v')
        .split('.')
        .map(str::parse::<u32>);
    matches!(
        (parts.next(), parts.next()),
        (Some(Ok(20)), Some(Ok(19..)))
            | (Some(Ok(22)), Some(Ok(12..)))
            | (Some(Ok(23..)), Some(Ok(_)))
    )
}

pub fn start(dir: &Path) -> io::Result<(WebServer, u16)> {
    let script = dir.join("server.mjs");
    let mut server = WebServer(
        Command::new(node()?)
            .arg(script)
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_PATH")
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?,
    );
    let output = server.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let line = BufReader::new(output).lines().next().transpose();
        let _ = tx.send(line);
    });
    let line = rx
        .recv_timeout(Duration::from_secs(15))
        .map_err(|_| io::Error::other("Vite 启动超时"))??;
    let port = line
        .as_deref()
        .and_then(|s| s.strip_prefix("ready "))
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|port| *port != 0)
        .ok_or_else(|| io::Error::other("Vite 未返回本机监听端口，请检查安装包和 Node.js"))?;
    Ok((server, port))
}

impl WebServer {
    pub fn monitor(mut self, on_failure: impl FnOnce() + Send + 'static) -> mpsc::Sender<()> {
        let (stop, rx) = mpsc::channel();
        thread::spawn(move || {
            while let Err(mpsc::RecvTimeoutError::Timeout) =
                rx.recv_timeout(Duration::from_millis(100))
            {
                if !matches!(self.0.try_wait(), Ok(None)) {
                    eprintln!("[Vite] 网页服务意外停止，退出应用");
                    on_failure();
                    break;
                }
            }
            drop(self);
        });
        stop
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn vite_node_versions() {
        for version in ["v20.19.0", "v22.12.0\n", "v24.22.1"] {
            assert!(super::compatible(version));
        }
        for version in ["v18.19.1", "v20.18.0", "v21.1.0", "v22.11.0", ""] {
            assert!(!super::compatible(version));
        }
    }
}
