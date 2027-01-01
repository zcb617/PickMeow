use crate::models::{
    archive::{Article, Block, Snapshot},
    article_format::{deserialize_format, validated_format, ArticleFormatSegment},
    x::source,
    ImportResult,
};
use chrono::DateTime;
use serde::Deserialize;
use serde_json::Value;
use std::{
    fs,
    io::ErrorKind,
    path::{Component, Path, PathBuf},
};

#[derive(Default, Deserialize)]
#[serde(default)]
struct Raw {
    kind: String,
    url: String,
    title: String,
    body: String,
    published: Option<String>,
    collected: Option<String>,
    complete: Option<bool>,
    missing: Vec<String>,
    archive: Value,
    metrics: Value,
    blocks: Vec<RawBlock>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawBlock {
    #[serde(rename = "type")]
    kind: String,
    text: Option<String>,
    #[serde(deserialize_with = "deserialize_format")]
    format: Option<Vec<ArticleFormatSegment>>,
    file: Option<String>,
    url: Option<String>,
    missing_reason: Option<String>,
}

fn timestamp(raw: &str) -> ImportResult<i64> {
    Ok(DateTime::parse_from_rfc3339(raw)?.timestamp_millis())
}

fn metric(raw: &Value, names: &[&str], chinese: &str) -> Option<i64> {
    let words: Vec<_> = raw["原始互动"]
        .as_str()
        .unwrap_or_default()
        .split_whitespace()
        .collect();
    let number = |s: &str| {
        let s = s.trim();
        let mut groups = s.split(',');
        let first = groups.next()?;
        if (s.contains(',') && first.len() > 3) || first.is_empty() || groups.any(|g| g.len() != 3)
        {
            return None;
        }
        s.replace(',', "").parse::<i64>().ok().filter(|n| *n >= 0)
    };
    words
        .windows(2)
        .find_map(|pair| {
            if names.contains(&pair[1].trim_end_matches(',')) {
                number(pair[0])
            } else {
                None
            }
        })
        .or_else(|| raw[chinese].as_str().and_then(number))
        .or_else(|| raw[chinese].as_i64().filter(|n| *n >= 0))
}

pub fn snapshot(time: String, metrics: &Value) -> ImportResult<Snapshot> {
    Ok(Snapshot {
        ms: timestamp(&time)?,
        raw_time: time,
        values: [
            metric(metrics, &["view", "views"], "浏览"),
            metric(metrics, &["like", "likes"], "点赞"),
            metric(metrics, &["bookmark", "bookmarks"], "收藏"),
            metric(metrics, &["reply", "replies"], "回复"),
            metric(metrics, &["repost", "reposts"], "转帖"),
        ],
        raw: metrics.to_string(),
    })
}

// Both import and preview validate every component, including directories that may
// have been replaced with links since import. No WebView-supplied paths are used.
pub fn safe_path(base: &Path, relative: &str) -> ImportResult<PathBuf> {
    let mut path = base.to_owned();
    if relative.is_empty() || relative.contains('\\') || (cfg!(windows) && relative.contains(':')) {
        return Err("路径不安全".into());
    }
    for part in Path::new(relative).components() {
        let Component::Normal(name) = part else {
            return Err("路径越界".into());
        };
        path.push(name);
        if path.symlink_metadata()?.is_symlink() {
            return Err("不跟随符号链接".into());
        }
    }
    Ok(path)
}

pub(super) fn read_optional(dir: &Path, name: &str) -> ImportResult<Option<String>> {
    let path = dir.join(name);
    let meta = match path.symlink_metadata() {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{name}：{e}").into()),
    };
    if !meta.is_file() || meta.len() > 32 * 1024 * 1024 {
        return Err(format!("{name}：不是普通文件或超过 32 MiB").into());
    }
    Ok(Some(
        fs::read_to_string(path).map_err(|e| format!("{name}：{e}"))?,
    ))
}

pub(super) fn cover_file(dir: &Path, id: &str) -> ImportResult<Option<String>> {
    #[derive(Deserialize)]
    struct Metadata {
        url: String,
        cover: Option<String>,
    }
    let Some(json) = read_optional(dir, "原始数据.json")? else {
        return Ok(None);
    };
    let meta: Metadata = serde_json::from_str(&json)?;
    if source(&meta.url)?.0 != id {
        return Err("封面归档与文章 ID 不一致".into());
    }
    Ok(meta.cover.filter(|file| !file.trim().is_empty()))
}

fn block(dir: &Path, raw: RawBlock) -> ImportResult<Block> {
    let mut missing = None;
    match raw.kind.as_str() {
        "text" if raw.text.is_some() => (),
        "image" | "video" => {
            missing = match &raw.file {
                None => Some("未保存".into()),
                Some(file) => match safe_path(dir, file) {
                    Ok(path) if path.is_file() && path.metadata()?.len() > 0 => None,
                    Ok(_) => Some(format!("{file}：文件为空或不可读")),
                    Err(e) => Some(format!("{file}：{e}")),
                },
            };
        }
        _ => return Err(format!("无法解析正文块：{}", raw.kind).into()),
    }
    if raw.kind == "video" && missing.is_some() {
        if let Some(reason) = raw
            .missing_reason
            .filter(|reason| !reason.trim().is_empty())
        {
            missing = Some(reason);
        }
    }
    let format = raw
        .format
        .and_then(|format| validated_format(&raw.kind, raw.text.as_deref(), format));
    Ok(Block {
        kind: raw.kind,
        text: raw.text,
        format,
        file: raw.file,
        url: raw.url.filter(|s| !s.is_empty()),
        missing,
        online_video_url: None,
    })
}

// Only the line-based format produced by the local X archive, not arbitrary HTML.
fn markdown(md: &str) -> Vec<RawBlock> {
    let mut result = Vec::new();
    for line in md.lines().map(str::trim).filter(|s| !s.is_empty()) {
        if line.starts_with("# ")
            || line.starts_with("> 归档缺件")
            || line.starts_with("[查看原文整页截图]")
            || (line.starts_with('@') && line.contains("[原文]("))
        {
            continue;
        }
        let mut b = RawBlock::default();
        if let Some((_, path)) = line
            .strip_prefix("![")
            .and_then(|s| s.strip_suffix(')'))
            .and_then(|s| s.split_once("]("))
        {
            b.kind = "image".into();
            b.file = Some(path.into());
        } else if line.starts_with("（视频 ") && line.ends_with("未保存）") {
            b.kind = "video".into();
        } else {
            b.kind = "text".into();
            b.text = Some(line.to_owned());
        }
        result.push(b);
    }
    result
}

pub fn parse(root: &Path, relative: &str) -> ImportResult<(Article, Option<Snapshot>)> {
    let dir = safe_path(root, relative)?;
    let json = read_optional(&dir, "原始数据.json")?;
    let excerpt = read_optional(&dir, "采集摘录.md")?;
    let excerpt_source = excerpt
        .as_deref()
        .map(|text| {
            text.lines()
                .find_map(|s| {
                    s.trim()
                        .strip_prefix("原址：")
                        .or_else(|| s.trim().strip_prefix("原址:"))
                })
                .ok_or("采集摘录.md：缺少原址")
                .and_then(|s| source(s).map_err(|_| "采集摘录.md：原址无效"))
        })
        .transpose()?;
    let (author, title) = relative.split_once('/').ok_or("目录层级不正确")?;
    let mut item = Article {
        root: root.to_str().ok_or("归档路径编码无效")?.into(),
        relative: relative.into(),
        author: author.into(),
        title: title.into(),
        excerpt,
        ..Default::default()
    };
    let Some(json) = json else {
        let (id, handle) = excerpt_source.ok_or("缺少原始数据.json 或采集摘录.md")?;
        item.id = id;
        item.handle = handle;
        item.state = "excerpt".into();
        item.url = format!("https://x.com/{}/status/{}", &item.handle[1..], item.id);
        return Ok((item, None));
    };
    let mut raw: Raw = serde_json::from_str(&json).map_err(|e| format!("原始数据.json：{e}"))?;
    if raw.kind != "article" {
        return Err("原始数据.json：不是 X Article".into());
    }
    (item.id, item.handle) = source(&raw.url).map_err(|e| format!("原始数据.json：{e}"))?;
    if excerpt_source.is_some_and(|(id, _)| id != item.id) {
        return Err("摘录与原始数据的帖子 ID 不一致".into());
    }
    item.url = raw.url;
    let has_raw_title = !raw.title.trim().is_empty();
    if has_raw_title {
        item.title = raw.title;
    }
    item.published = raw.published.filter(|s| !s.is_empty());
    item.published_ms = item
        .published
        .as_deref()
        .map(timestamp)
        .transpose()
        .map_err(|e| format!("原始数据.json：发布时间无效 {e}"))?;
    let mut unverified = raw.complete == Some(false)
        || raw.missing.iter().any(|s| s.contains("正文"))
        || raw.archive["missing"].as_array().is_some_and(|a| {
            a.iter()
                .any(|v| v.as_str().is_some_and(|s| s.contains("正文")))
        });
    if raw.blocks.is_empty() {
        if let Some(md) = read_optional(&dir, "原文.md")? {
            unverified |= md
                .lines()
                .any(|l| l.starts_with("> 归档缺件") && l.contains("正文"));
            raw.blocks = markdown(&md);
        }
        if !raw.blocks.iter().any(|b| b.kind == "text") && !raw.body.trim().is_empty() {
            raw.blocks.push(RawBlock {
                kind: "text".into(),
                text: Some(raw.body.clone()),
                ..Default::default()
            });
        }
    }
    item.blocks = raw
        .blocks
        .into_iter()
        .map(|b| block(&dir, b))
        .collect::<ImportResult<_>>()?;
    let text = item
        .blocks
        .iter()
        .filter_map(|b| b.text.as_deref())
        .collect::<Vec<_>>()
        .join("\n");
    if text.trim().is_empty() && !(raw.complete == Some(true) && has_raw_title) {
        return Err("原始数据.json 和原文.md 均无可读正文".into());
    }
    item.body = if raw.body.trim().is_empty() {
        text
    } else {
        raw.body
    };
    item.state = if unverified { "unverified" } else { "full" }.into();
    let observation = raw
        .collected
        .filter(|t| !t.is_empty())
        .map(|t| snapshot(t, &raw.metrics))
        .transpose()
        .map_err(|e| format!("原始数据.json：采集时间无效 {e}"))?;
    Ok((item, observation))
}
