// Cargo tracks path dependencies, but not changes behind a fixed --extern path.
// These two roots cover all workspace members: social-model and arch-check.
#[cfg(target_os = "linux")]
fn main() {
    use std::{fs, path::Path};

    let project = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .map(|dir| dir.join("third-party"))
        .find(|dir| dir.is_dir())
        .expect("缺少 third-party 依赖清单");
    let release = Path::new(env!("SOCIAL_BINARY_RELEASE"));
    let read = |path: &Path| {
        println!("cargo:rerun-if-changed={}", path.display());
        fs::read(path).unwrap_or_else(|e| {
            panic!("无法读取 {}：{e}；请执行 npm run rust:deps", path.display())
        })
    };
    read(&release.join("generation"));
    for name in ["Cargo.toml", "Cargo.lock"] {
        if read(&project.join(name)) != read(&release.join(name)) {
            panic!("公共二进制库与当前工作区 third-party/{name} 不匹配；请执行 npm run rust:deps");
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {}
