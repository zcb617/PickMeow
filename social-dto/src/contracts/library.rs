use super::{safe_integer::LosslessInteger, JsInteger};
use crate::models::{
    archive::{self, Span},
    article_format::ArticleFormatSegment,
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
enum ArticleState {
    Full,
    Excerpt,
    Unverified,
}

impl TryFrom<String> for ArticleState {
    type Error = &'static str;

    fn try_from(state: String) -> Result<Self, Self::Error> {
        serde_json::from_value(state.into()).map_err(|_| "未知的文章状态")
    }
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
enum BlockKind {
    Text,
    Image,
    Video,
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct ArticleBlock {
    kind: BlockKind,
    text: Option<String>,
    missing: Option<String>,
    #[serde(rename = "onlineVideoUrl", skip_serializing_if = "Option::is_none")]
    online_video_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    format: Option<Vec<ArticleFormatSegment>>,
}

impl TryFrom<archive::Block> for ArticleBlock {
    type Error = &'static str;

    fn try_from(block: archive::Block) -> Result<Self, Self::Error> {
        Ok(Self {
            kind: serde_json::from_value(block.kind.into()).map_err(|_| "未知的正文块类型")?,
            text: block.text,
            missing: block.missing,
            online_video_url: block.online_video_url,
            format: block.format,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct ArticleDto {
    id: String,
    url: String,
    handle: String,
    author: String,
    title: String,
    excerpt: Option<String>,
    state: ArticleState,
    published_ms: Option<JsInteger>,
    published: Option<String>,
    blocks: Vec<ArticleBlock>,
}

impl TryFrom<archive::Article> for ArticleDto {
    type Error = &'static str;

    fn try_from(article: archive::Article) -> Result<Self, Self::Error> {
        Ok(Self {
            id: article.id,
            url: article.url,
            handle: article.handle,
            author: article.author,
            title: article.title,
            excerpt: article.excerpt,
            state: article.state.try_into()?,
            published_ms: article.published_ms.map(JsInteger::try_from).transpose()?,
            published: article.published,
            blocks: article
                .blocks
                .into_iter()
                .map(ArticleBlock::try_from)
                .collect::<Result<_, _>>()?,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ArticleVersionDto {
    version_id: JsInteger,
    collected_ms: Option<JsInteger>,
    is_latest: bool,
    state: ArticleState,
    missing: JsInteger,
    managed: bool,
}

impl TryFrom<archive::ArticleVersion> for ArticleVersionDto {
    type Error = &'static str;

    fn try_from(version: archive::ArticleVersion) -> Result<Self, Self::Error> {
        Ok(Self {
            version_id: version.version_id.try_into()?,
            collected_ms: version.collected_ms.map(JsInteger::try_from).transpose()?,
            is_latest: version.is_latest,
            state: version.state.try_into()?,
            missing: version.missing.try_into()?,
            managed: version.managed,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ResyncResultDto {
    id: String,
    version_id: JsInteger,
    collected_ms: JsInteger,
    missing: Vec<String>,
    restricted: bool,
    versions: Vec<ArticleVersionDto>,
    article: ArticleDto,
}

impl TryFrom<archive::Resynced> for ResyncResultDto {
    type Error = &'static str;

    fn try_from(resynced: archive::Resynced) -> Result<Self, Self::Error> {
        Ok(Self {
            id: resynced.id,
            version_id: resynced.version_id.try_into()?,
            collected_ms: resynced.collected_ms.try_into()?,
            missing: resynced.missing,
            restricted: resynced.restricted,
            versions: resynced
                .versions
                .into_iter()
                .map(ArticleVersionDto::try_from)
                .collect::<Result<_, _>>()?,
            article: resynced.article.try_into()?,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct ArticleRow {
    id: String,
    author: String,
    handle: String,
    title: String,
    published: Option<String>,
    state: ArticleState,
    missing: JsInteger,
    managed: bool,
    views: Option<LosslessInteger>,
    likes: Option<LosslessInteger>,
    bookmarks: Option<LosslessInteger>,
    replies: Option<LosslessInteger>,
    reposts: Option<LosslessInteger>,
    favorite: bool,
}

impl TryFrom<archive::Row> for ArticleRow {
    type Error = &'static str;

    fn try_from(row: archive::Row) -> Result<Self, Self::Error> {
        Ok(Self {
            id: row.id,
            author: row.author,
            handle: row.handle,
            title: row.title,
            published: row.published,
            state: row.state.try_into()?,
            missing: row.missing.try_into()?,
            managed: row.managed,
            views: row.views.map(LosslessInteger::from),
            likes: row.likes.map(LosslessInteger::from),
            bookmarks: row.bookmarks.map(LosslessInteger::from),
            replies: row.replies.map(LosslessInteger::from),
            reposts: row.reposts.map(LosslessInteger::from),
            favorite: row.favorite,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(rename_all = "lowercase")]
enum SnippetField {
    Handle,
    Excerpt,
    Body,
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
struct ArticleSnippet {
    field: SnippetField,
    before: String,
    matched: String,
    after: String,
}

impl TryFrom<archive::Snippet> for ArticleSnippet {
    type Error = &'static str;

    fn try_from(snippet: archive::Snippet) -> Result<Self, Self::Error> {
        Ok(Self {
            field: serde_json::from_value(snippet.field.into())
                .map_err(|_| "未知的搜索片段来源")?,
            before: snippet.before,
            matched: snippet.matched,
            after: snippet.after,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct SearchHitDto {
    id: String,
    rank: LosslessInteger,
    snippet: Option<ArticleSnippet>,
    author: Vec<(JsInteger, JsInteger)>,
    title: Vec<(JsInteger, JsInteger)>,
    handle: Vec<(JsInteger, JsInteger)>,
}

pub(super) fn spans(spans: Vec<Span>) -> Result<Vec<(JsInteger, JsInteger)>, &'static str> {
    spans
        .into_iter()
        .map(|(start, end)| Ok((start.try_into()?, end.try_into()?)))
        .collect()
}

impl TryFrom<archive::SearchHit> for SearchHitDto {
    type Error = &'static str;

    fn try_from(hit: archive::SearchHit) -> Result<Self, Self::Error> {
        Ok(Self {
            id: hit.id,
            rank: hit.rank.into(),
            snippet: hit.snippet.map(ArticleSnippet::try_from).transpose()?,
            author: spans(hit.author)?,
            title: spans(hit.title)?,
            handle: spans(hit.handle)?,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct ImportProgress {
    total: JsInteger,
    added: JsInteger,
    updated: JsInteger,
    skipped: JsInteger,
    failed: JsInteger,
}

impl TryFrom<archive::Progress> for ImportProgress {
    type Error = &'static str;

    fn try_from(p: archive::Progress) -> Result<Self, Self::Error> {
        Ok(Self {
            total: p.total.try_into()?,
            added: p.added.try_into()?,
            updated: p.updated.try_into()?,
            skipped: p.skipped.try_into()?,
            failed: p.failed.try_into()?,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct ImportReport {
    // The explicitly selected root is shown in ImportButton; per-article paths are not public.
    root: String,
    #[serde(flatten)]
    counts: ImportProgress,
    issues: Vec<String>,
}

impl TryFrom<archive::Report> for ImportReport {
    type Error = &'static str;

    fn try_from(report: archive::Report) -> Result<Self, Self::Error> {
        Ok(Self {
            root: report.root,
            counts: report.counts.try_into()?,
            issues: report.issues,
        })
    }
}
