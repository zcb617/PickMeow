use super::JsInteger;
use crate::models::{archive, batch};
use serde::Serialize;

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(tag = "phase", rename_all = "lowercase")]
pub enum RepairProgressDto {
    Connecting,
    Verifying,
    Downloading {
        done: JsInteger,
        total: JsInteger,
        failed: JsInteger,
        item: String,
    },
    Saving {
        downloaded: JsInteger,
        total: JsInteger,
    },
}

impl TryFrom<archive::RepairProgress> for RepairProgressDto {
    type Error = &'static str;

    fn try_from(progress: archive::RepairProgress) -> Result<Self, Self::Error> {
        use archive::RepairProgress;
        Ok(match progress {
            RepairProgress::Connecting => Self::Connecting,
            RepairProgress::Verifying => Self::Verifying,
            RepairProgress::Downloading {
                done,
                total,
                failed,
                item,
            } => Self::Downloading {
                done: done.try_into()?,
                total: total.try_into()?,
                failed: failed.try_into()?,
                item,
            },
            RepairProgress::Saving { downloaded, total } => Self::Saving {
                downloaded: downloaded.try_into()?,
                total: total.try_into()?,
            },
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct MediaRepairDto {
    saved: JsInteger,
    remaining: Vec<String>,
}

impl TryFrom<archive::MediaRepair> for MediaRepairDto {
    type Error = &'static str;

    fn try_from(result: archive::MediaRepair) -> Result<Self, Self::Error> {
        Ok(Self {
            saved: result.saved.try_into()?,
            remaining: result.remaining,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct BatchMediaProgress {
    planned: JsInteger,
    saved: JsInteger,
    index: JsInteger,
    articles: JsInteger,
    title: String,
    progress: RepairProgressDto,
}

impl TryFrom<batch::MediaProgress> for BatchMediaProgress {
    type Error = &'static str;

    fn try_from(p: batch::MediaProgress) -> Result<Self, Self::Error> {
        Ok(Self {
            planned: p.planned.try_into()?,
            saved: p.saved.try_into()?,
            index: p.index.try_into()?,
            articles: p.articles.try_into()?,
            title: p.title,
            progress: p.progress.try_into()?,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct BatchMediaResult {
    planned: JsInteger,
    saved: JsInteger,
    issues: Vec<String>,
}

impl TryFrom<batch::MediaResult> for BatchMediaResult {
    type Error = &'static str;

    fn try_from(result: batch::MediaResult) -> Result<Self, Self::Error> {
        Ok(Self {
            planned: result.planned.try_into()?,
            saved: result.saved.try_into()?,
            issues: result.issues,
        })
    }
}
