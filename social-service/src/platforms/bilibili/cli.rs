use super::BilibiliError;
use super::BilibiliError::{Cancelled, InvalidResponse, TemporaryFiles};
use crate::platforms::ytd;
use serde::de::DeserializeOwned;
use std::{path::PathBuf, sync::Arc};
use tokio::time::Instant;

use super::YtdPolicy;
pub(super) use ytd::{Invocations, Operation};

pub(super) struct Cli {
    pub executable: PathBuf,
    pub temp_root: PathBuf,
    pub invocations: Arc<Invocations>,
    pub policy: YtdPolicy,
}

impl Default for Cli {
    fn default() -> Self {
        Self::with_policy(YtdPolicy::default())
    }
}

impl Cli {
    pub(super) fn with_policy(policy: YtdPolicy) -> Self {
        let cli = ytd::Cli::with_policy(YtdPolicy {
            provider_url: None,
            ..policy
        });
        Self {
            executable: cli.executable,
            temp_root: cli.temp_root,
            invocations: cli.invocations,
            policy: cli.policy,
        }
    }

    pub(super) async fn invoke<T: DeserializeOwned>(
        &self,
        operation: Operation<'_>,
    ) -> Result<T, BilibiliError> {
        self.invoke_with_audio_marker(operation, &mut None).await
    }

    pub(super) async fn invoke_with_audio_marker<T: DeserializeOwned>(
        &self,
        operation: Operation<'_>,
        audio_finished: &mut Option<Instant>,
    ) -> Result<T, BilibiliError> {
        ytd::Cli {
            executable: self.executable.clone(),
            temp_root: self.temp_root.clone(),
            invocations: self.invocations.clone(),
            policy: self.policy.clone(),
        }
        .invoke_with_audio_marker(operation, audio_finished)
        .await
        .map_err(|error| match error {
            ytd::Error::Updating | ytd::Error::Busy(_) => BilibiliError::Updating,
            ytd::Error::Cancelled => Cancelled,
            ytd::Error::InvalidResponse => InvalidResponse,
            ytd::Error::TemporaryFiles => TemporaryFiles,
            ytd::Error::DependencyUnavailable => BilibiliError::DependencyUnavailable,
            ytd::Error::RequestFailed => BilibiliError::RequestFailed,
            ytd::Error::TranscriptFailed => BilibiliError::TranscriptFailed,
            ytd::Error::Remote(error, transcript) => remote_reason(
                &error,
                if transcript {
                    BilibiliError::TranscriptFailed
                } else {
                    BilibiliError::RequestFailed
                },
            ),
        })
    }
}

fn remote_reason(error: &ytd::CliError, fallback: BilibiliError) -> BilibiliError {
    use super::{
        BilibiliError::{
            AccessRestricted, AudioIncomplete, AudioLanguageUnconfirmed, Cancelled,
            CookiesUnavailable, DependencyUnavailable, IdentityMismatch, ModelPreparationFailed,
            ModelUnavailable, NoAudioOnly, NotPublished, PrivateOrMembersOnly, TimedOut,
            TranscriptionFailed, TranscriptionIncomplete, TranscriptionLanguageMismatch,
            UnconfirmedVideo, UnsupportedVideo, VideoUnavailable,
        },
        Restriction,
    };
    let message = error.message.as_deref().unwrap_or_default().to_lowercase();
    if message.contains("cookies 文件不存在或不可读") {
        return CookiesUnavailable;
    }
    if ["需要登录", "登录已失效", "login required", "not logged in"]
        .iter()
        .any(|v| message.contains(v))
    {
        return AccessRestricted(Restriction::LoginRequired);
    }
    if [
        "412",
        "-352",
        "访问频繁",
        "请求被平台拦截",
        "rate limit",
        "too many requests",
        "http 429",
    ]
    .iter()
    .any(|v| message.contains(v))
    {
        return AccessRestricted(Restriction::RateLimit);
    }
    match error.detail.as_deref() {
        Some("unsupported_video") => UnsupportedVideo,
        Some("private_or_members_only") => PrivateOrMembersOnly,
        Some("video_unavailable") => VideoUnavailable,
        Some("not_published") => NotPublished,
        Some("video_unconfirmed") => UnconfirmedVideo,
        Some("identity_mismatch") => IdentityMismatch,
        Some("cancelled") => Cancelled,
        Some("model_unavailable") => ModelUnavailable,
        Some("model_preparation_failed") => ModelPreparationFailed,
        Some("no_audio_only") => NoAudioOnly,
        Some("audio_language_unconfirmed") => AudioLanguageUnconfirmed,
        Some("audio_duration_unconfirmed" | "audio_incomplete") => AudioIncomplete,
        Some("transcription_failed") => TranscriptionFailed,
        Some("transcription_incomplete") => TranscriptionIncomplete,
        Some("transcription_language_mismatch") => TranscriptionLanguageMismatch,
        Some("dependency_unavailable") => DependencyUnavailable,
        Some(
            "metadata_timeout"
            | "subtitle_timeout"
            | "audio_timeout"
            | "model_preparation_timeout"
            | "transcription_timeout",
        ) => TimedOut,
        Some("metadata_restricted" | "subtitle_restricted" | "audio_restricted") => {
            AccessRestricted(Restriction::Unknown)
        }
        _ if error.code == "MISSING_DEPENDENCY" => DependencyUnavailable,
        _ if error.code == "CANCELLED" => Cancelled,
        // ytd 0.3.4 reports these info diagnostics only in message.
        _ if error.code == "EXECUTION_FAILED" && error.detail.is_none() => {
            if [
                "当前账号权限不足或内容受访问限制",
                "supporter-only",
                "充电专属",
            ]
            .iter()
            .any(|value| message.contains(value))
            {
                PrivateOrMembersOnly
            } else if message.contains("资源不存在、已删除或当前地区不可用") {
                VideoUnavailable
            } else {
                fallback
            }
        }
        _ => fallback,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::bilibili::Restriction;
    #[test]
    fn video_error_details_are_classified_without_leaking_remote_diagnostics() {
        for (detail, expected) in [
            (
                "private_or_members_only",
                BilibiliError::PrivateOrMembersOnly,
            ),
            ("video_unavailable", BilibiliError::VideoUnavailable),
            ("unsupported_video", BilibiliError::UnsupportedVideo),
        ] {
            for fallback in [
                BilibiliError::RequestFailed,
                BilibiliError::TranscriptFailed,
            ] {
                let error = remote_reason(
                    &ytd::CliError {
                        code: "EXECUTION_FAILED".into(),
                        detail: Some(detail.into()),
                        message: Some("remote diagnostic /private/cookies.txt token=secret".into()),
                    },
                    fallback,
                );
                assert_eq!(error, expected);
                assert!(!error.to_string().contains("/private/cookies.txt"));
                assert!(!error.to_string().contains("secret"));
            }
        }
        assert_eq!(
            BilibiliError::VideoUnavailable.to_string(),
            "该 B 站视频不存在、已删除或不可访问"
        );
    }

    #[test]
    fn legacy_video_messages_apply_only_to_execution_failures_without_detail() {
        for (message, expected) in [
            (
                "当前账号权限不足或内容受访问限制",
                BilibiliError::PrivateOrMembersOnly,
            ),
            (
                "This is SUPPORTER-ONLY",
                BilibiliError::PrivateOrMembersOnly,
            ),
            ("充电专属", BilibiliError::PrivateOrMembersOnly),
            (
                "查询 B 站分 P 目录失败：资源不存在、已删除或当前地区不可用",
                BilibiliError::VideoUnavailable,
            ),
        ] {
            for fallback in [
                BilibiliError::RequestFailed,
                BilibiliError::TranscriptFailed,
            ] {
                let mut remote = ytd::CliError {
                    code: "EXECUTION_FAILED".into(),
                    detail: None,
                    message: Some(format!("{message} /private/cookies.txt token=secret")),
                };
                let error = remote_reason(&remote, fallback);
                assert_eq!(error, expected);
                assert!(!error.to_string().contains("/private/cookies.txt"));
                assert!(!error.to_string().contains("secret"));
                remote.code = "OTHER_ERROR".into();
                assert_eq!(remote_reason(&remote, fallback), fallback);
                remote.code = "EXECUTION_FAILED".into();
                remote.detail = Some("unknown_detail".into());
                assert_eq!(remote_reason(&remote, fallback), fallback);
                remote.detail = Some("metadata_timeout".into());
                assert_eq!(remote_reason(&remote, fallback), BilibiliError::TimedOut);
            }
        }
        assert_eq!(
            remote_reason(
                &ytd::CliError {
                    code: "EXECUTION_FAILED".into(),
                    detail: None,
                    message: Some("ordinary request failure".into()),
                },
                BilibiliError::RequestFailed,
            ),
            BilibiliError::RequestFailed
        );
    }

    #[test]
    fn bilibili_access_errors_are_classified_without_leaking_credentials() {
        for (message, reason) in [
            ("HTTP Error 412", Restriction::RateLimit),
            ("-352", Restriction::RateLimit),
            ("-412", Restriction::RateLimit),
            ("访问频繁或请求被平台拦截", Restriction::RateLimit),
            ("需要登录或登录已失效", Restriction::LoginRequired),
        ] {
            let err = remote_reason(
                &ytd::CliError {
                    code: "EXECUTION_FAILED".into(),
                    detail: None,
                    message: Some(format!("{message} secret-file-path")),
                },
                BilibiliError::RequestFailed,
            );
            assert_eq!(err, BilibiliError::AccessRestricted(reason));
            assert!(err.to_string().contains("采集配置"));
            assert!(err.to_string().contains("检查 B 站 Cookies"));
            assert!(!err.to_string().contains("secret-file-path"));
        }
    }
}
