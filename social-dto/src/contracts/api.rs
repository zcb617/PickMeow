use crate::models::{api, harness};
use serde::{Deserialize, Serialize};

// Single scalar IPC argument: { harness: "codex" }, no nested request wrapper.
pub type HarnessSyncRequest = harness::HarnessKind;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct HarnessItemDto {
    kind: harness::HarnessKind,
    name: String,
    status: harness::HarnessStatus,
    installed: bool,
    mcp_configured: bool,
    mcp_synced: bool,
    skill_configured: bool,
    skill_synced: bool,
    mcp_path: String,
    skill_path: String,
    reasons: Vec<String>,
    error: Option<String>,
}
impl From<harness::HarnessItem> for HarnessItemDto {
    fn from(v: harness::HarnessItem) -> Self {
        Self {
            kind: v.kind,
            name: v.kind.name().into(),
            status: v.status,
            installed: v.installed,
            mcp_configured: v.mcp.configured,
            mcp_synced: v.mcp.synced,
            skill_configured: v.skill.configured,
            skill_synced: v.skill.synced,
            mcp_path: v.mcp_path.display().to_string(),
            skill_path: v.skill_path.display().to_string(),
            reasons: v.reasons,
            error: v.error,
        }
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct HarnessOverviewDto {
    ready: bool,
    service_running: bool,
    target_url: String,
    items: Vec<HarnessItemDto>,
}
impl From<harness::HarnessOverview> for HarnessOverviewDto {
    fn from(v: harness::HarnessOverview) -> Self {
        Self {
            ready: v.ready,
            service_running: v.service_running,
            target_url: v.target_url,
            items: v.items.into_iter().map(Into::into).collect(),
        }
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct HarnessBatchResultDto {
    updated: u32,
    failed: u32,
    items: Vec<HarnessItemDto>,
}
impl From<harness::HarnessBatchResult> for HarnessBatchResultDto {
    fn from(v: harness::HarnessBatchResult) -> Self {
        Self {
            updated: v.updated,
            failed: v.failed,
            items: v.items.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct SaveApiServiceRequest {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub token: String,
}
impl From<SaveApiServiceRequest> for api::ApiServiceConfig {
    fn from(v: SaveApiServiceRequest) -> Self {
        Self {
            enabled: v.enabled,
            host: v.host,
            port: v.port,
            token: v.token,
        }
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct ApiServiceConfigDto {
    enabled: bool,
    host: String,
    port: u16,
    token: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub enum ApiServiceStatus {
    Stopped,
    Running,
    Failed,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct ApiServiceStateDto {
    config: ApiServiceConfigDto,
    status: ApiServiceStatus,
    listening_addr: Option<String>,
    error: Option<String>,
}
impl From<(api::ApiServiceConfig, api::ApiServiceRuntime)> for ApiServiceStateDto {
    fn from((c, r): (api::ApiServiceConfig, api::ApiServiceRuntime)) -> Self {
        let (status, listening_addr, error) = match r {
            api::ApiServiceRuntime::Stopped => (ApiServiceStatus::Stopped, None, None),
            api::ApiServiceRuntime::Running(addr) => (ApiServiceStatus::Running, Some(addr), None),
            api::ApiServiceRuntime::Failed(e) => (ApiServiceStatus::Failed, None, Some(e)),
        };
        Self {
            config: ApiServiceConfigDto {
                enabled: c.enabled,
                host: c.host,
                port: c.port,
                token: c.token,
            },
            status,
            listening_addr,
            error,
        }
    }
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    #[default]
    Markdown,
    Json,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArticleRequest {
    pub id: String,
    #[serde(default)]
    pub format: Format,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormatQuery {
    #[serde(default)]
    pub format: Format,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchRequest {
    pub ids: Option<Vec<String>>,
    pub filter: Option<api::ArticleQuery>,
    pub limit: Option<u32>,
    #[serde(default)]
    pub format: Format,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricsRequest {
    pub ids: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricToolRequest {
    pub id: Option<String>,
    pub ids: Option<Vec<String>>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageToolRequest {
    pub id: String,
    pub cover: Option<bool>,
    pub position: Option<i64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VideoInfoToolRequest {
    pub id: String,
    pub position: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VideoFramesToolRequest {
    pub id: String,
    pub position: i64,
    pub count: Option<usize>,
    pub timestamps: Option<Vec<f64>>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleImageMetaDto {
    pub article_id: String,
    pub kind: api::ArticleImageKind,
    pub position: Option<i64>,
    pub mime_type: &'static str,
    pub bytes: usize,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleVideoFrameMetaDto {
    pub index: usize,
    pub timestamp_seconds: f64,
    pub mime_type: &'static str,
    pub bytes: usize,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleVideoFramesMetaDto {
    pub article_id: String,
    pub position: i64,
    pub duration_seconds: Option<f64>,
    pub frame_count: usize,
    pub frames: Vec<ArticleVideoFrameMetaDto>,
}

pub type ShortPostQuery = api::ShortPostQuery;
pub type ShortPostPageDto = api::ShortPostPage;
pub type ShortPostDetailDto = api::ShortPostDetail;
pub type CommentQuery = api::CommentQuery;
pub type CommentPageDto = api::CommentPage;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortPostRequest {
    pub id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortPostImageRequest {
    pub id: String,
    pub position: i64,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortPostImageMetaDto {
    pub short_post_id: String,
    pub position: i64,
    pub mime_type: &'static str,
    pub bytes: usize,
}

// Only public metadata and path-free blocks can enter either transport.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleContentDto {
    #[serde(flatten)]
    summary: api::ArticleSummary,
    collected_ms: Option<i64>,
    format: Format,
    images: Vec<api::ArticleImageRef>,
    videos: Vec<api::ArticleVideoRef>,
    markdown: Option<String>,
    blocks: Option<Vec<api::PublicBlock>>,
}
impl ArticleContentDto {
    pub fn new(a: api::ArticleContent, format: Format) -> Self {
        Self {
            summary: a.summary,
            collected_ms: a.collected_ms,
            format,
            images: a.images,
            videos: a.videos,
            markdown: matches!(format, Format::Markdown).then_some(a.markdown),
            blocks: matches!(format, Format::Json).then_some(a.blocks),
        }
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchDto {
    pub total: usize,
    pub items: Vec<ArticleContentDto>,
    pub missing_ids: Vec<String>,
}
#[derive(Serialize)]
pub struct MetricsDto {
    pub items: Vec<api::ArticleMetricsEntry>,
}
