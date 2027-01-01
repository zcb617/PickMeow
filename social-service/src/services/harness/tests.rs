use super::*;
use serde_json::{json, Value};
use std::fs;
use tempfile::{tempdir, TempDir};

const TOKEN: &str = "temporary-fixture-123";
fn setup() -> (TempDir, HarnessEnv) {
    let dir = tempdir().unwrap();
    let env = HarnessEnv::isolated(dir.path().join("fake-home"));
    fs::create_dir_all(&env.home).unwrap();
    (dir, env)
}
fn save(data: &Path, token: &str, port: u16) {
    api_config::save(
        data,
        ApiServiceConfig {
            token: token.into(),
            port,
            ..Default::default()
        },
    )
    .unwrap();
}
fn put(path: &Path, value: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, value).unwrap();
}
fn contents(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}
fn backup(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".social-workspace.bak");
    name.into()
}
fn parse(path: &Path) -> Value {
    serde_json::from_str(&contents(path)).unwrap()
}

#[test]
fn codex_comments_backups_drift_and_removal() {
    let (dir, mut env) = setup();
    let data = dir.path();
    env.codex_home = env.home.join("custom-codex");
    let path = env.codex_home.join("config.toml");
    let original = "# 保留注释\nmodel = 'custom' # 行尾\n\n[mcp_servers.other]\ncommand = 'x'\n";
    put(&path, original);
    put(&env.codex_home.join("skills/other/SKILL.md"), "private");
    let kind = HarnessKind::Codex;
    for token in ["", "short"] {
        save(data, token, 18321);
        assert!(sync_one(data, &env, kind).is_err());
        assert!(sync_all_installed(data, &env).is_err());
        assert_eq!(contents(&path), original);
        assert!(!backup(&path).exists())
    }
    save(data, TOKEN, 18321);
    let overview = inspect_all(data, &env, false).unwrap();
    assert!(overview.ready && !overview.service_running);
    assert_eq!(overview.items[0].status, HarnessStatus::NotConfigured);
    let item = sync_one(data, &env, kind).unwrap();
    assert_eq!(item.status, HarnessStatus::Synced);
    assert_eq!(contents(&backup(&path)), original);
    let installed = contents(&path);
    assert!(installed.starts_with(original));
    assert!(installed.contains("[mcp_servers.social-workspace]"));
    assert!(installed.contains("http://127.0.0.1:18321/mcp"));
    assert!(
        installed.contains("http_headers = { Authorization = \"Bearer temporary-fixture-123\" }"),
        "{installed}"
    );
    assert_eq!(
        item.skill_path,
        env.codex_home.join("skills/social-library/SKILL.md")
    );
    assert_eq!(contents(&item.skill_path), SKILL);
    assert!(SKILL.contains("<!-- social-library-version: 5 -->"));
    for required in [
        "list_short_posts",
        "get_short_post",
        "get_short_post_image",
        "list_comments",
        "onlyWithContent",
        "includeReposts",
        "textTruncated",
        "authorOnly",
        "directOnly",
        "not_collected",
        "failed",
    ] {
        assert!(SKILL.contains(required), "{required}");
    }
    assert!(SKILL.contains("`list_bilibili_videos`"));
    assert!(SKILL.contains("`get_bilibili_video`"));
    assert!(SKILL.contains("纯占位稿件和未采分集不会进入检索或正文结果"));
    assert!(!SKILL.contains(TOKEN));
    sync_one(data, &env, kind).unwrap();
    assert_eq!(contents(&path), installed);
    assert_eq!(contents(&backup(&path)), original);
    save(data, "different-token-123", 19555);
    put(&item.skill_path, "older");
    let overview = inspect_all(data, &env, true).unwrap();
    let old = &overview.items[0];
    assert_eq!(old.status, HarnessStatus::Outdated);
    assert_eq!(
        old.reasons,
        ["端口或 IP 已变更", "Token 已变更", "Skill 内容或版本已变更"]
    );
    let result = sync_all_installed(data, &env).unwrap();
    assert_eq!(result.updated, 1);
    assert_eq!(result.failed, 0);
    assert_eq!(contents(&backup(&path)), installed);
    assert_eq!(contents(&backup(&item.skill_path)), "older");
    assert!(contents(&path).contains("19555/mcp"));
    assert!(!contents(&path).contains(TOKEN));
    assert_eq!(sync_all_installed(data, &env).unwrap().updated, 0);
    save(data, "", 19555);
    let removed = remove_one(data, &env, kind).unwrap();
    assert_eq!(removed.status, HarnessStatus::NotConfigured);
    assert!(!item.skill_path.parent().unwrap().exists());
    assert_eq!(
        contents(&env.codex_home.join("skills/other/SKILL.md")),
        "private"
    );
    assert!(contents(&path).contains(original));
    assert!(!contents(&path).contains("social-workspace"));
}

#[test]
fn four_json_formats_preserve_user_data_and_unrelated_servers() {
    let (dir, mut env) = setup();
    let data = dir.path();
    save(data, TOKEN, 18321);
    env.pi_agent_dir = env.home.join("pi-override");
    env.xdg_config_home = env.home.join("xdg");
    for (kind, file, root, transport) in [
        (HarnessKind::Pi, "pi-override/mcp.json", "pi-override", None),
        (
            HarnessKind::Opencode,
            "xdg/opencode/opencode.json",
            "xdg/opencode",
            Some("remote"),
        ),
        (
            HarnessKind::Antigravity,
            ".gemini/config/mcp_config.json",
            ".gemini/config",
            None,
        ),
        (
            HarnessKind::ClaudeCode,
            ".claude.json",
            ".claude",
            Some("http"),
        ),
    ] {
        let path = env.home.join(file);
        let skill = env.home.join(root).join("skills/social-library/SKILL.md");
        let servers = if kind == HarnessKind::Opencode {
            "/mcp/servers"
        } else {
            "/mcpServers"
        };
        let mut original = json!({"projects":{"foo":{"mcpServers":{"other":true}}},"theme":"dark","loginCount":123,"mcp":{"other":1,"servers":{}},"mcpServers":{}});
        original.pointer_mut(servers).unwrap()["other"] = json!({"url":"https://other.example/"});
        put(&path, &original.to_string());
        let item = sync_one(data, &env, kind).unwrap();
        assert_eq!(item.status, HarnessStatus::Synced);
        assert_eq!(item.mcp_path, path);
        assert_eq!(item.skill_path, skill);
        assert_eq!(contents(&skill), SKILL);
        assert_eq!(parse(&backup(&path)), original);
        let installed = parse(&path);
        let entry = &installed.pointer(servers).unwrap()["social-workspace"];
        assert_eq!(entry["url"], "http://127.0.0.1:18321/mcp");
        assert_eq!(entry["headers"]["Authorization"], format!("Bearer {TOKEN}"));
        assert_eq!(entry["type"].as_str(), transport);
        if kind == HarnessKind::Pi {
            assert!(entry["description"].is_string())
        }
        if kind == HarnessKind::Antigravity {
            let mut legacy = installed.clone();
            let server = legacy["mcpServers"]["social-workspace"]
                .as_object_mut()
                .unwrap();
            let url = server.remove("url").unwrap();
            server.insert("serverUrl".into(), url);
            put(&path, &legacy.to_string());
            assert_eq!(
                inspect_all(data, &env, false).unwrap().items[3].status,
                HarnessStatus::Synced
            )
        }
        save(data, "different-token-123", 19191);
        let changed = sync_one(data, &env, kind).unwrap();
        assert_eq!(changed.status, HarnessStatus::Synced);
        assert_eq!(
            parse(&path).pointer(servers).unwrap()["social-workspace"]["url"],
            "http://127.0.0.1:19191/mcp"
        );
        fs::remove_file(&skill).unwrap();
        let part = inspect_all(data, &env, false)
            .unwrap()
            .items
            .into_iter()
            .find(|v| v.kind == kind)
            .unwrap();
        assert_eq!(part.reasons, ["缺少 Skill"]);
        remove_one(data, &env, kind).unwrap();
        assert_eq!(parse(&path), original);
        assert!(!skill.parent().unwrap().exists());
        save(data, TOKEN, 18321);
    }
}
#[test]
fn errors_are_isolated_and_never_overwrite_malformed_files() {
    let (dir, env) = setup();
    let data = dir.path();
    save(data, TOKEN, 18321);
    let first = inspect_all(data, &env, false).unwrap();
    assert!(first
        .items
        .iter()
        .all(|v| v.status == HarnessStatus::NotInstalled));
    assert_eq!(sync_all_installed(data, &env).unwrap().updated, 0);
    assert!(sync_one(data, &env, HarnessKind::Codex).is_err());
    assert!(!env.codex_home.exists());
    for (kind, bad) in [
        (HarnessKind::Codex, "[broken"),
        (HarnessKind::Pi, "{broken"),
        (HarnessKind::ClaudeCode, "{\"mcpServers\":[]}"),
    ] {
        let loc = Location::resolve(&env, kind);
        put(loc.mcp_path(), bad);
        put(loc.skill_path(), "original");
        assert!(sync_one(data, &env, kind).is_err());
        assert!(remove_one(data, &env, kind).is_err());
        assert_eq!(contents(loc.mcp_path()), bad);
        assert_eq!(contents(loc.skill_path()), "original");
        assert!(!backup(loc.mcp_path()).exists());
    }
    let jsonc = env.home.join(".opencode/opencode.jsonc");
    put(&jsonc, "// keep\n{}");
    fs::create_dir_all(env.home.join(".gemini")).unwrap();
    let batch = sync_all_installed(data, &env).unwrap();
    assert_eq!(batch.failed, 4);
    assert_eq!(batch.updated, 1);
    assert_eq!(batch.items[3].status, HarnessStatus::Synced);
    assert!(batch.items[2].error.as_ref().unwrap().contains("jsonc"));
    assert!(!jsonc.with_extension("json").exists());
    assert_eq!(contents(&jsonc), "// keep\n{}");
    fs::remove_file(&jsonc).unwrap();
    assert_eq!(
        sync_one(data, &env, HarnessKind::Opencode)
            .unwrap()
            .mcp_path,
        jsonc.with_extension("json")
    );
}
#[test]
fn local_addresses_and_token_preconditions() {
    for (host, expected) in [
        ("0.0.0.0", "127.0.0.1"),
        ("::", "[::1]"),
        ("::1", "[::1]"),
        ("2001:db8::1", "[2001:db8::1]"),
        ("192.168.1.2", "192.168.1.2"),
    ] {
        let target = Target::from_config(ApiServiceConfig {
            host: host.into(),
            token: TOKEN.into(),
            ..Default::default()
        });
        assert_eq!(target.url, format!("http://{expected}:18321/mcp"));
    }
    for token in [
        "abcdefghijklmnop ",
        "abcdefghijklmnop\nx",
        "abcdefghijklmnop x",
    ] {
        assert!(
            !Target::from_config(ApiServiceConfig {
                token: token.into(),
                ..Default::default()
            })
            .ready
        )
    }
}
#[cfg(unix)]
#[test]
fn executables_permissions_symlinks_and_failed_skill_write() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let (dir, mut env) = setup();
    let data = dir.path();
    save(data, TOKEN, 18321);
    let bin = env.home.join("bin");
    env.path_bins.push(bin.clone());
    put(&bin.join("pi"), "");
    fs::set_permissions(bin.join("pi"), fs::Permissions::from_mode(0o700)).unwrap();
    let item = sync_one(data, &env, HarnessKind::Pi).unwrap();
    let path = &item.mcp_path;
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(path), 0o600);
    fs::set_permissions(path, fs::Permissions::from_mode(0o640)).unwrap();
    save(data, TOKEN, 18322);
    sync_one(data, &env, HarnessKind::Pi).unwrap();
    assert_eq!(mode(path), 0o640);
    assert_eq!(mode(&backup(path)), 0o640);
    let before = contents(path);
    save(data, TOKEN, 18323);
    put(&item.skill_path, "old skill");
    fs::create_dir(backup(&item.skill_path)).unwrap();
    assert!(sync_one(data, &env, HarnessKind::Pi).is_err());
    assert_eq!(contents(path), before);
    assert_eq!(contents(&item.skill_path), "old skill");
    fs::remove_dir_all(item.skill_path.parent().unwrap()).unwrap();
    let other = env.home.join("other");
    put(&other.join("SKILL.md"), "untouched");
    symlink(&other, item.skill_path.parent().unwrap()).unwrap();
    assert!(remove_one(data, &env, HarnessKind::Pi).is_err());
    assert_eq!(contents(&other.join("SKILL.md")), "untouched");
    assert_eq!(contents(path), before);
}
