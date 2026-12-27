mod formatted_markdown;

use super::{parse, store};
use crate::{
    db,
    models::{
        archive::{filename, Target},
        capture::Capture,
        ImportResult,
    },
};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
};
fn children(dir: &Path) -> ImportResult<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() && !entry.file_name().to_string_lossy().starts_with('.') {
            paths.push(entry.path());
        }
    }
    paths.sort();
    Ok(paths)
}

pub fn folders(root: &Path) -> ImportResult<(PathBuf, Vec<PathBuf>)> {
    let root = root.canonicalize()?;
    if root
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("YouTube"))
    {
        return Err("此版本只支持 X 归档，请选择采集数据下的 X 子目录".into());
    }
    if root.join("X").is_dir() && root.join("YouTube").is_dir() {
        return Err("请选择采集数据下的 X 子目录，而不是平台的上级目录".into());
    }
    let mut folders = Vec::new();
    for author in children(&root)? {
        folders
            .extend(children(&author).map_err(|e| format!("无法读取 {}：{e}", author.display()))?);
    }
    if !folders.iter().any(|dir| {
        ["原始数据.json", "采集摘录.md"]
            .iter()
            .any(|f| dir.join(f).symlink_metadata().is_ok())
    }) {
        return Err(
            "未找到 X 归档。请选择包含「作者 / 文章 / 原始数据.json 或采集摘录.md」的目录。".into(),
        );
    }
    Ok((root, folders))
}
fn directory(parent: &Path, name: &str) -> ImportResult<PathBuf> {
    if name.is_empty() {
        return Err("归档目录名称无效".into());
    }
    let dir = parent.join(name);
    if !dir.try_exists()? {
        fs::create_dir(&dir)?;
    }
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() || meta.is_symlink() {
        return Err("归档目录不是普通目录".into());
    }
    Ok(dir)
}

// Keep source text literal in Markdown; only our own local media links are active.
fn literal(text: &str) -> String {
    let mut result = String::new();
    for ch in text.chars() {
        match ch {
            '&' => result.push_str("&amp;"),
            '<' => result.push_str("&lt;"),
            '>' => result.push_str("&gt;"),
            _ => {
                if "\\[]*_`~|#".contains(ch) {
                    result.push('\\');
                }
                result.push(ch);
            }
        }
    }
    result
}

pub fn stage(data: &Path, author: &str) -> ImportResult<(PathBuf, tempfile::TempDir)> {
    let root = directory(&directory(data, "采集数据")?, "X")?;
    let parent = directory(&root, author)?;
    let stage = tempfile::Builder::new()
        .prefix(".采集中-")
        .tempdir_in(parent)?;
    fs::create_dir(stage.path().join("图片"))?;
    fs::create_dir(stage.path().join("视频"))?;
    Ok((root, stage))
}
pub(super) fn markdown(handle: &str, item: &Capture) -> ImportResult<String> {
    let mut lines = vec![
        format!("# {}", literal(&item.title)),
        format!("@{} · {} · [原文]({})", handle, item.published, item.url),
    ];
    let mut words = String::new();
    for block in &item.blocks {
        match block.kind.as_str() {
            "text" => {
                let text = block.text.as_deref().ok_or("正文块缺少文字")?;
                words.push_str(text);
                if let Some(format) = &block.format {
                    lines.extend(formatted_markdown::render(format));
                } else {
                    lines.push(literal(text));
                }
            }
            "image" | "video" => {
                let (prefix, label) = if block.kind == "image" {
                    ("!", "图片")
                } else {
                    ("", "视频")
                };
                lines.push(match &block.file {
                    Some(path) => format!("{prefix}[{label}]({path})"),
                    None => format!("（{label}未保存）"),
                });
            }
            _ => return Err("内容块类型无效".into()),
        }
    }
    if words.split_whitespace().collect::<String>()
        != item.body.split_whitespace().collect::<String>()
    {
        return Err("图文块与正文不一致，未入库".into());
    }
    Ok(lines.join("\n\n") + "\n")
}

pub fn publish(
    data: &Path,
    root: &Path,
    target: &Target,
    stage: tempfile::TempDir,
    item: &Capture,
    schedule: Option<crate::models::metrics::Schedule>,
) -> ImportResult<()> {
    let text = markdown(&target.handle, item)?;
    let stamp = chrono::DateTime::parse_from_rfc3339(&item.published)?
        .format("%Y-%m-%d_%H-%M-%S")
        .to_string();
    let stem = format!("{stamp}-{}", filename(&item.title));
    let parent = root.join(&target.name);
    let mut name = stem.clone();
    if parent.join(&name).try_exists()? {
        name = format!("{stem}-{}", target.id);
    }
    let dest = parent.join(&name);
    if dest.symlink_metadata().is_ok() {
        return Err("已有同名归档，未覆盖，请检查归档目录".into());
    }
    let mut raw = serde_json::to_value(item)?;
    raw["kind"] = json!("article");
    raw["id"] = json!(target.id);
    raw["author"] = json!(format!("@{}", target.handle));
    raw["followers"] = serde_json::Value::Null;
    fs::write(stage.path().join("原文.md"), text)?;
    fs::write(
        stage.path().join("原始数据.json"),
        serde_json::to_vec_pretty(&raw)?,
    )?;
    let staged = stage
        .path()
        .file_name()
        .and_then(|x| x.to_str())
        .ok_or("归档临时目录无效")?;
    let (mut article, snapshot) = parse::parse(root, &format!("{}/{staged}", target.name))?;
    if article.id != target.id || article.state != "full" || snapshot.is_none() {
        return Err("归档校验失败，未入库".into());
    }
    article.relative = format!("{}/{name}", target.name);
    let mut db = db::open(data)?;
    fs::rename(stage.path(), &dest)?;
    // Publish first so a committed row always points at complete files. Roll back
    // only the directory we just created, never someone else's existing archive.
    if let Err(err) = store::save_at(&mut db, article, snapshot, schedule) {
        let _ = fs::rename(&dest, stage.path());
        return Err(err);
    }
    Ok(())
}

fn limited_title(title: &str) -> String {
    let clean = filename(title);
    let mut out = String::new();
    for ch in clean.chars() {
        if out.len() + ch.len_utf8() > 140 {
            break;
        }
        out.push(ch);
    }
    out.trim_matches([' ', '.']).to_owned()
}

fn exists_any(path: &Path) -> ImportResult<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn unique_version_name(parent: &Path, stem: &str, pull_stamp: &str) -> ImportResult<String> {
    let first = format!("{stem}-同步_{pull_stamp}");
    if !exists_any(&parent.join(&first))? {
        return Ok(first);
    }
    for seq in 2..=1000 {
        let candidate = format!("{stem}-同步_{pull_stamp}-{seq}");
        if !exists_any(&parent.join(&candidate))? {
            return Ok(candidate);
        }
    }
    Err("无法为新版本分配不重名的归档目录".into())
}

/// Publish a freshly resynced full article into its own immutable archive directory
/// and append a new version row without touching any existing archive.
pub fn publish_version(
    data: &Path,
    root: &Path,
    target: &Target,
    stage: tempfile::TempDir,
    item: &Capture,
) -> ImportResult<(i64, i64)> {
    let text = markdown(&target.handle, item)?;
    let pub_stamp = chrono::DateTime::parse_from_rfc3339(&item.published)?
        .format("%Y-%m-%d_%H-%M-%S")
        .to_string();
    let pull_dt = chrono::DateTime::parse_from_rfc3339(&item.collected)?;
    let collected_ms = pull_dt.timestamp_millis();
    let pull_stamp = pull_dt.format("%Y-%m-%d_%H-%M-%S").to_string();
    let title_part = limited_title(&item.title);
    let stem = if title_part.is_empty() {
        format!("{pub_stamp}-{}", target.id)
    } else {
        format!("{pub_stamp}-{title_part}")
    };
    let parent = root.join(&target.name);
    let name = unique_version_name(&parent, &stem, &pull_stamp)?;
    let dest = parent.join(&name);
    if dest.symlink_metadata().is_ok() {
        return Err("已有同名归档，未覆盖，请检查归档目录".into());
    }
    let mut raw = serde_json::to_value(item)?;
    raw["kind"] = json!("article");
    raw["id"] = json!(target.id);
    raw["author"] = json!(format!("@{}", target.handle));
    raw["followers"] = serde_json::Value::Null;
    fs::write(stage.path().join("原文.md"), text)?;
    fs::write(
        stage.path().join("原始数据.json"),
        serde_json::to_vec_pretty(&raw)?,
    )?;
    let staged = stage
        .path()
        .file_name()
        .and_then(|x| x.to_str())
        .ok_or("归档临时目录无效")?;
    let (mut article, snapshot) = parse::parse(root, &format!("{}/{staged}", target.name))?;
    if article.id != target.id || article.state != "full" || snapshot.is_none() {
        return Err("归档校验失败，未入库".into());
    }
    article.relative = format!("{}/{name}", target.name);
    let missing_count = article
        .blocks
        .iter()
        .filter(|b| b.missing.is_some())
        .count()
        + super::repair::missing_extra_count(&item.missing);
    let mut db = db::open(data)?;
    fs::rename(stage.path(), &dest)?;
    match store::save_resync_version(
        &mut db,
        article,
        collected_ms,
        &item.collected,
        missing_count,
    ) {
        Ok(version_id) => Ok((version_id, collected_ms)),
        Err(err) => {
            let _ = fs::rename(&dest, stage.path());
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_formats_valid_sidecars_without_activating_source_markup() -> ImportResult<()> {
        let text = "标题 次题 小题 !安全<img>![图](https://remote.test/p.png) 引用 一 二 无序\n```\n<div>只作代码</div> 甲|乙 丙 `x y";
        let item: Capture = serde_json::from_value(json!({
            "url":"https://x.com/example/status/7", "title":"样稿", "published":"2026-12-01T00:00:00Z",
            "body":text, "complete":true, "metrics":{}, "links":[],
            "blocks":[{"type":"text", "text":text, "format":[
                {"kind":"heading1","runs":[{"text":"标题"}]},
                {"kind":"heading2","runs":[{"text":"次题"}]},
                {"kind":"heading3","runs":[{"text":"小题"}]},
                {"kind":"paragraph","runs":[{"text":"!"},
                    {"text":"安全","strike":true,"link":"https://example.org/a(b)?x=1&y=2"},
                    {"text":"<img>![图](https://remote.test/p.png)"}]},
                {"kind":"quote","runs":[{"text":"引用"}]},
                {"kind":"ordered","runs":[{"text":"一"}]},
                {"kind":"ordered","runs":[{"text":"二"}]},
                {"kind":"unordered","runs":[{"text":"无序"}]},
                {"kind":"code","runs":[{"text":"```\n<div>只作代码</div>"}]},
                {"kind":"divider","runs":[]},
                {"kind":"tableHeader","runs":[{"text":"甲|乙"},{"text":"丙"}]},
                {"kind":"tableRow","runs":[{"text":"`x","code":true},{"text":"y"}]}
            ]}]
        }))?;
        let md = markdown("example", &item)?;
        assert!(md.contains("\n# 标题\n\n## 次题\n\n### 小题\n"));
        assert!(md.contains(r"\![~~安全~~](<https://example.org/a(b)?x=1&amp;y=2>)&lt;img&gt;\!\[图\](https://remote.test/p.png)"));
        assert!(md.contains("\n> 引用\n\n1. 一\n1. 二\n\n- 无序\n"));
        assert!(md.contains("\n````\n```\n<div>只作代码</div>\n````\n\n---\n"));
        assert!(md.contains("\n| 甲\\|乙 | 丙 |\n| --- | --- |\n| `` `x `` | y |\n"));
        Ok(())
    }
}
