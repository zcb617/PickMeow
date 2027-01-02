use super::JsInteger;
use crate::models::archive::{AuthorItemKind, AuthorProgress, AuthorReport, AuthorReportItem};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
enum AuthorPhase {
    Scan,
    Collect,
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct AuthorProgressDto {
    phase: AuthorPhase,
    found: JsInteger,
    done: JsInteger,
}

impl TryFrom<AuthorProgress> for AuthorProgressDto {
    type Error = &'static str;

    fn try_from(p: AuthorProgress) -> Result<Self, Self::Error> {
        Ok(Self {
            phase: serde_json::from_value(p.phase.into()).map_err(|_| "未知的作者采集阶段")?,
            found: p.found.try_into()?,
            done: p.done.try_into()?,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct AuthorReportItemDto {
    id: String,
    url: String,
    title: Option<String>,
    kind: AuthorItemKind,
    reason: String,
}

impl From<AuthorReportItem> for AuthorReportItemDto {
    fn from(item: AuthorReportItem) -> Self {
        Self {
            id: item.id,
            url: item.url,
            title: item.title,
            kind: item.kind,
            reason: item.reason,
        }
    }
}

// Standalone collection, attempt details and live events use this projection. Older reports may
// know the article count but not the number of missing media items.
#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct AuthorReportDto {
    // Only true for a confirmed profile without Articles, not an empty time window.
    #[serde(rename = "noArticleTab")]
    no_article_tab: bool,
    from: JsInteger,
    to: JsInteger,
    oldest: Option<JsInteger>,
    found: JsInteger,
    added: JsInteger,
    existing: JsInteger,
    skipped: JsInteger,
    failed: JsInteger,
    items: Vec<AuthorReportItemDto>,
    partial: JsInteger,
    missing_items: Option<JsInteger>,
    first: Option<String>,
    incomplete: Option<String>,
}

impl TryFrom<AuthorReport> for AuthorReportDto {
    type Error = &'static str;

    fn try_from(r: AuthorReport) -> Result<Self, Self::Error> {
        Ok(Self {
            no_article_tab: r.no_article_tab,
            from: r.from.try_into()?,
            to: r.to.try_into()?,
            oldest: r.oldest.map(JsInteger::try_from).transpose()?,
            found: r.found.try_into()?,
            added: r.added.try_into()?,
            existing: r.existing.try_into()?,
            skipped: r.skipped.try_into()?,
            failed: r.failed.try_into()?,
            items: r.items.into_iter().map(Into::into).collect(),
            partial: r.partial.try_into()?,
            missing_items: r.missing_items.map(JsInteger::try_from).transpose()?,
            first: r.first,
            incomplete: r.incomplete,
        })
    }
}
