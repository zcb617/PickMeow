use crate::models::{
    updates::{Manifest, Package},
    ImportResult,
};
use social_common::http::stream_get;
use std::path::Path;

pub const LATEST: &str = "https://github.com/zcb617/PickMeow/releases/latest/download/latest.json";

pub async fn fetch(url: &str) -> ImportResult<Manifest> {
    let mut data = Vec::new();
    stream_get(url, !cfg!(test), |chunk| {
        data.extend_from_slice(chunk);
        Ok(())
    })
    .await?;
    Ok(serde_json::from_slice(&data)?)
}

pub fn package(manifest: &Manifest) -> ImportResult<&Package> {
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return Err("当前平台暂不支持自动更新".into());
    }
    let package = manifest
        .platforms
        .get("linux-x86_64")
        .ok_or("未提供当前平台的更新包")?;
    if package.filename != format!("social-desktop_{}_amd64.deb", manifest.version)
        || package.size == 0
    {
        return Err("更新包信息不完整".into());
    }
    Ok(package)
}

pub async fn download(
    package: &Package,
    mut append: impl FnMut(&[u8], u8) -> ImportResult<()>,
) -> ImportResult<()> {
    let mut received = 0u64;
    stream_get(&package.url, !cfg!(test), |chunk| {
        received += chunk.len() as u64;
        append(
            chunk,
            (received.saturating_mul(100) / package.size).min(99) as u8,
        )
    })
    .await
}

// Keep the old process alive until authorization and dpkg succeed. Only dpkg
// runs elevated; the restart waiter inherits the desktop user's session.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub fn install(path: &Path) -> ImportResult<()> {
    use std::process::Command;
    let exe = std::env::current_exe()?;
    let status = Command::new("/usr/bin/pkexec")
        .args(["/usr/bin/dpkg", "--refuse-downgrade", "--install"])
        .arg(path)
        .status()
        .map_err(|_| "无法启动系统安装程序")?;
    if !status.success() {
        return Err(match status.code() {
            Some(126) => "已取消安装",
            Some(127) => "未获得安装授权",
            _ => "安装失败，请检查系统软件包状态后重试",
        }
        .into());
    }
    Command::new("/bin/sh")
        .args([
            "-c",
            r#"/usr/bin/tail --pid="$1" -f /dev/null; exec "$2" --runtime=release"#,
            "pickmeow-restart",
        ])
        .arg(std::process::id().to_string())
        .arg(exe)
        .spawn()
        .map_err(|_| "安装成功，请手动重启拾喵")?;
    Ok(())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub fn install(_: &Path) -> ImportResult<()> {
    Err("当前平台暂不支持自动更新".into())
}
