use std::path::{Path, PathBuf};
use std::process::Command;

// Re-link tauri_build when its precompiled library changes at the same path.
#[cfg(target_os = "linux")]
const _: &[u8] = include_bytes!(concat!(env!("SOCIAL_BINARY_RELEASE"), "/generation"));

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let mut command = Command::new("git");
    command.current_dir(root).arg("--git-dir=.git").args(args);
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            command.env_remove(key);
        }
    }
    let output = command.output().ok()?;
    output.status.success().then_some(())?;
    String::from_utf8(output.stdout)
        .ok()
        .map(|s| s.trim_end().to_owned())
}

fn build_revision(root: &Path) -> Option<String> {
    let dot_git = root.join(".git");
    if !dot_git.exists() {
        // An export or staged snapshot must never pick up Git metadata from another tree.
        return None;
    }
    if dot_git.is_file() {
        println!("cargo:rerun-if-changed={}", dot_git.display());
    }
    let git_path = |name: &str| {
        git(
            root,
            &["rev-parse", "--path-format=absolute", "--git-path", name],
        )
        .map(PathBuf::from)
    };
    if let Some(head) = git_path("HEAD").filter(|path| path.is_file()) {
        println!("cargo:rerun-if-changed={}", head.display());
    }
    if let Some(branch) =
        git(root, &["symbolic-ref", "-q", "HEAD"]).and_then(|name| git_path(&name))
    {
        let branch_watch = branch.ancestors().find(|path| path.exists())?;
        println!("cargo:rerun-if-changed={}", branch_watch.display());
        if let Some(packed) = git_path("packed-refs").filter(|path| path.is_file()) {
            println!("cargo:rerun-if-changed={}", packed.display());
        }
    }
    git(root, &["rev-parse", "--short=7", "HEAD"]).filter(|revision| {
        (7..=64).contains(&revision.len()) && revision.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

fn main() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.ancestors().nth(2).expect("desktop workspace root");
    let revision = build_revision(root).unwrap_or_default();
    println!("cargo:rustc-env=SOCIAL_BUILD_REVISION={revision}");
    println!("cargo:rerun-if-changed=../package.json");
    tauri_build::build()
}
