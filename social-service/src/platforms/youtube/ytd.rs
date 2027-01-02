use crate::models::youtube::Restriction;
use std::fmt;
use tokio::time::Instant;

mod channel;
mod cli;
mod cover;
mod po_token;
mod scan;
mod wire;

#[cfg(test)]
mod tests;

pub(crate) use channel::channel_profile;
pub use cli::shutdown_ytd_invocations;
pub(crate) use cli::ytd_exit_signal;
pub use cover::{cover, valid_cover};
pub use po_token::{PoTokenSession, YtdPolicy};
pub(crate) use scan::{scan_with_policy, ArchivedPublication, ScanContext};
pub use wire::{info, info_with_policy, transcript, transcript_with_policy};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum YoutubeError {
    InvalidLink,
    InvalidChannel,
    InvalidWindow,
    UnsupportedVideo,
    NotPublished,
    UnconfirmedVideo,
    IdentityMismatch,
    PublicationTimeMissing,
    IncompleteList,
    InvalidResponse,
    Updating,
    DependencyUnavailable,
    CookiesUnavailable,
    ModelUnavailable,
    ModelPreparationFailed,
    NoAudioOnly,
    AudioLanguageUnconfirmed,
    AudioIncomplete,
    TranscriptionFailed,
    TranscriptionIncomplete,
    TranscriptionLanguageMismatch,
    PrivateOrMembersOnly,
    AccessRestricted(Restriction),
    TimedOut,
    Cancelled,
    RequestFailed,
    TranscriptFailed,
    TemporaryFiles,
}

impl fmt::Display for YoutubeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidLink => "请输入有效的 YouTube 视频链接",
            Self::InvalidChannel => "请输入有效的 YouTube 频道主页",
            Self::InvalidWindow => "YouTube 采集时间范围无效",
            Self::UnsupportedVideo => {
                "仅支持普通视频，不支持 Shorts、直播、直播回放、播放列表或社区帖子"
            }
            Self::NotPublished => "该 YouTube 视频尚未正式发布",
            Self::UnconfirmedVideo => "无法确认 YouTube 视频身份、类型或资料",
            Self::IdentityMismatch => "YouTube 返回的视频或频道与请求不符",
            Self::PublicationTimeMissing => "YouTube 未返回可判断采集范围的发布日期",
            Self::IncompleteList => "无法确认 YouTube 频道的视频列表已完整覆盖采集范围",
            Self::InvalidResponse => "ytd 返回的结果有误或不完整",
            Self::CookiesUnavailable => "Cookies 文件不存在或不可读，请在采集配置中重新选择",
            Self::Updating => "视频采集引擎 ytd 正在更新，请稍后再试",
            Self::DependencyUnavailable => "无法运行 ytd 或缺少所需组件",
            Self::ModelUnavailable => "ytd 缺少本地语音识别模型",
            Self::ModelPreparationFailed => "本地语音识别模型准备失败",
            Self::NoAudioOnly => "没有可用的纯音频流，未下载完整视频",
            Self::AudioLanguageUnconfirmed => "无法确认哪条纯音频流为视频原声",
            Self::AudioIncomplete => "纯音频不完整或时长与视频不符",
            Self::TranscriptionFailed => "本地语音识别失败或转写设备不可用",
            Self::TranscriptionIncomplete => "本地语音转写结果不完整",
            Self::TranscriptionLanguageMismatch => "语音转写检测到的语言与视频原声不符",
            Self::PrivateOrMembersOnly => "该视频为私人视频或会员专属视频",
            Self::AccessRestricted(reason) => return reason.fmt(f),
            Self::TimedOut => "ytd 操作超时",
            Self::Cancelled => "ytd 操作已取消",
            Self::RequestFailed => "无法从 YouTube 取得视频资料",
            Self::TranscriptFailed => "ytd 未能取得有效的 YouTube 逐字稿",
            Self::TemporaryFiles => "无法创建 ytd 的独立临时目录",
        })
    }
}

impl std::error::Error for YoutubeError {}

pub(crate) struct RequestEnd {
    pub at: Instant,
    pub error: Option<YoutubeError>,
}

/// Each scan request uses the caller's pacing and task controls, including retries.
pub(crate) struct RequestHooks<B, E> {
    pub before: B,
    pub finished: E,
}

impl<B: AsyncFn() -> bool, E: AsyncFn(RequestEnd) -> Result<bool, YoutubeError>>
    RequestHooks<B, E>
{
    pub(crate) async fn request<T>(
        &self,
        invoke: impl AsyncFn() -> Result<T, YoutubeError>,
        remote_finished: impl Fn(&T) -> Option<Instant>,
    ) -> Result<T, YoutubeError> {
        loop {
            if !(self.before)().await {
                return Err(YoutubeError::Cancelled);
            }
            let result = invoke().await;
            let end = RequestEnd {
                at: result
                    .as_ref()
                    .ok()
                    .and_then(&remote_finished)
                    .unwrap_or_else(Instant::now),
                error: result.as_ref().err().copied(),
            };
            if !(self.finished)(end).await? {
                return result;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Eligibility {
    /// `info` can rule out some types but only the transcript command confirms a normal video.
    Unconfirmed,
    Normal,
    Unsupported,
    NotPublished,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Metrics {
    pub observed_ms: i64,
    pub view_count: Option<u64>,
    pub like_count: Option<u64>,
    pub comment_count: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoInfo {
    pub video_id: String,
    pub channel_id: String,
    pub channel_handle_key: Option<String>,
    pub channel_name: String,
    pub title: String,
    pub url: String,
    pub eligibility: Eligibility,
    pub published_ms: Option<i64>,
    /// YYYY-MM-DD, as reported by ytd.
    pub published_date: Option<String>,
    pub duration_seconds: Option<f64>,
    pub thumbnail_url: Option<String>,
    pub metrics: Metrics,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordOffset {
    pub offset_ms: i64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub text: String,
    pub append: bool,
    pub offsets: Vec<WordOffset>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Transcript {
    pub video: VideoInfo,
    pub text: String,
    pub language: Option<String>,
    pub segments: Vec<Segment>,
    /// Present when ytd's completed audio download was observed before local transcription.
    pub(crate) remote_finished: Option<tokio::time::Instant>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanIssue {
    pub video_id: Option<String>,
    pub reason: YoutubeError,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChannelScan {
    pub channel_id: Option<String>,
    /// Window candidates; archive only after `transcript` confirms they are ordinary videos.
    pub videos: Vec<VideoInfo>,
    /// The scan confirmed at least one already-archived video in the window without a detail request.
    pub(crate) archived_in_window: bool,
    /// False means the service must not advance a channel checkpoint, even if some entries succeeded.
    pub complete: bool,
    pub issues: Vec<ScanIssue>,
}
