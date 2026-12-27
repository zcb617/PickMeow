//! Update managed archives only. The original text, snapshots and account cursors are not written.
use super::{
    files,
    parse::{self, read_optional, safe_path},
    store,
};
use crate::{
    db,
    models::{
        archive::{Article, MediaGap, MediaSlot},
        capture::Capture,
        ImportResult,
    },
};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const JSON: &str = "原始数据.json";
const MD: &str = "原文.md";

fn directory(data: &Path, relative: &str) -> ImportResult<PathBuf> {
    let root = safe_path(data, "采集数据/X")?;
    safe_path(&root, relative)
}

fn extras(missing: &[String]) -> (bool, bool) {
    (
        missing.iter().any(|s| s.starts_with("封面未保存")),
        missing.iter().any(|s| s.starts_with("头像未保存")),
    )
}

pub(super) fn missing_extra_count(missing: &[String]) -> usize {
    let (cover, avatar) = extras(missing);
    usize::from(cover) + usize::from(avatar)
}

pub(super) fn extra_count(data: &Path, relative: &str) -> ImportResult<i64> {
    #[derive(Deserialize)]
    struct Metadata {
        missing: Vec<String>,
    }
    let dir = directory(data, relative)?;
    let raw = read_optional(&dir, JSON)?.ok_or("缺少归档")?;
    Ok(i64::try_from(missing_extra_count(
        &serde_json::from_str::<Metadata>(&raw)?.missing,
    ))?)
}

pub struct Workspace {
    dir: PathBuf,
    original: String,
    markdown: String,
    raw: Value,
    item: Capture,
    stage: tempfile::TempDir,
}

impl Workspace {
    pub fn open(data: &Path, old: &Article) -> ImportResult<Self> {
        let root = data.join("采集数据/X");
        if Path::new(&old.root) != root {
            return Err("仅支持补采客户端保存的文章，外部归档保持只读".into());
        }
        let dir = directory(data, &old.relative)?;
        let original = read_optional(&dir, JSON)?.ok_or("缺少原始数据")?;
        let raw: Value = serde_json::from_str(&original)?;
        let mut item: Capture = serde_json::from_value(raw.clone())?;
        if raw["id"] != old.id
            || parse::parse(&root, &old.relative)?.0 != *old
            || item.blocks.len() != old.blocks.len()
        {
            return Err("原始数据与素材索引不一致，未补采".into());
        }
        for (block, saved) in item.blocks.iter_mut().zip(&old.blocks) {
            block.file.clone_from(&saved.file);
        }
        item.missing = serde_json::from_value(raw["missing"].clone())?;
        let markdown = files::markdown(old.handle.trim_start_matches('@'), &item)?;
        if read_optional(&dir, MD)?.as_deref() != Some(&markdown) {
            return Err("原文.md 已修改，不覆盖本地编辑".into());
        }
        let stage = tempfile::Builder::new().prefix(".补采-").tempdir_in(&dir)?;
        fs::create_dir(stage.path().join("图片"))?;
        fs::create_dir(stage.path().join("视频"))?;
        Ok(Self {
            dir,
            original,
            markdown,
            raw,
            item,
            stage,
        })
    }

    pub fn folder(&self) -> &Path {
        self.stage.path()
    }
    pub fn missing_extras(&self) -> (bool, bool) {
        extras(&self.item.missing)
    }

    pub fn commit(
        mut self,
        data: &Path,
        old: &Article,
        gaps: &[MediaGap],
        run: Option<i64>,
    ) -> ImportResult<()> {
        let mut db = db::open(data)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if store::detail(&tx, &old.id)? != *old
            || directory(data, &old.relative)? != self.dir
            || read_optional(&self.dir, JSON)?.as_ref() != Some(&self.original)
            || read_optional(&self.dir, MD)?.as_ref() != Some(&self.markdown)
        {
            return Err("归档在补采期间已变化，未写入".into());
        }
        let current_version: Option<i64> = tx.query_row(
            "SELECT current_version_id FROM articles WHERE article_id=?1",
            [&old.id],
            |r| r.get(0),
        )?;
        let mut copies = vec![];
        for gap in gaps {
            let Some((file, method)) = &gap.saved else {
                continue;
            };
            let src = safe_path(self.folder(), file)?;
            let dest = self.dir.join(file);
            if let Some((parent, _)) = file.split_once('/') {
                safe_path(&self.dir, parent)?;
            }
            if dest.symlink_metadata().is_ok() {
                return Err("已有同名媒体，不覆盖".into());
            }
            copies.push((src, dest));
            let marker = match gap.slot {
                MediaSlot::Image(i) | MediaSlot::Video(i) => {
                    let b = &mut self.raw["blocks"][i];
                    b["file"] = json!(file);
                    b["method"] = json!(method);
                    b["url"] = json!(gap.source);
                    if matches!(gap.slot, MediaSlot::Video(_)) {
                        b.as_object_mut()
                            .ok_or("视频归档内容无效")?
                            .remove("missing_reason");
                    }
                    self.item.blocks[i].file = Some(file.clone());
                    let pos = i64::try_from(i)?;
                    if tx.execute("UPDATE blocks SET relative_file=?1,source_url=?2,missing_reason=NULL WHERE article_id=?3 AND position=?4 AND missing_reason IS NOT NULL",params![file,gap.source,old.id,pos])? != 1 {
                        return Err("媒体位置已变化".into());
                    }
                    if let Some(vid) = current_version {
                        if tx.execute("UPDATE article_version_blocks SET relative_file=?1,source_url=?2,missing_reason=NULL WHERE version_id=?3 AND position=?4 AND missing_reason IS NOT NULL",params![file,gap.source,vid,pos])? != 1 {
                            return Err("当前版本媒体位置已变化".into());
                        }
                    }
                    format!("{} 未保存", gap.stem)
                }
                MediaSlot::Cover => {
                    self.raw["cover"] = json!(file);
                    "封面未保存".into()
                }
                MediaSlot::Avatar => {
                    self.raw["avatar"] = json!(file);
                    "头像未保存".into()
                }
            };
            self.item.missing.retain(|s| !s.starts_with(&marker));
        }
        super::history::media::repaired(
            &tx,
            &old.id,
            run,
            copies.len(),
            gaps.len() - copies.len(),
        )?;
        self.raw["missing"] = json!(self.item.missing);
        let text = files::markdown(old.handle.trim_start_matches('@'), &self.item)?;
        let json = serde_json::to_vec_pretty(&self.raw)?;
        let mut installed = vec![];
        let mut changed_md = false;
        let mut changed_json = false;
        // Hard links publish without clobbering files. Only replace metadata after all files exist.
        let result: ImportResult<()> = (|| {
            for (src, dest) in copies {
                fs::hard_link(src, &dest)?;
                installed.push(dest);
            }
            if text != self.markdown {
                replace(&self.dir, MD, text.as_bytes())?;
                changed_md = true;
            }
            replace(&self.dir, JSON, &json)?;
            changed_json = true;
            tx.commit()?;
            Ok(())
        })();
        if result.is_err() {
            if changed_json {
                replace(&self.dir, JSON, self.original.as_bytes())?;
            }
            if changed_md {
                replace(&self.dir, MD, self.markdown.as_bytes())?;
            }
            for file in installed {
                fs::remove_file(file)?;
            }
        }
        result
    }
}

fn replace(dir: &Path, name: &str, bytes: &[u8]) -> ImportResult<()> {
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(bytes)?;
    temp.persist(dir.join(name))?;
    Ok(())
}
