use super::po_token::{self, YtdPolicy};
use super::YoutubeError;
use super::YoutubeError::{Cancelled, InvalidResponse, TemporaryFiles, TimedOut};
use crate::platforms::ytd;
use serde::de::DeserializeOwned;
use std::{path::PathBuf, sync::Arc};
use tokio::time::Instant;

pub(crate) use ytd::ytd_exit_signal;
pub(super) use ytd::{CliError, Envelope, Invocation, InvocationDir, Invocations, Operation, POLL};

pub fn shutdown_ytd_invocations() -> bool {
    let finished = ytd::shutdown_ytd_invocations();
    po_token::shutdown();
    finished
}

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
        let cli = ytd::Cli::with_policy(policy);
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
    ) -> Result<T, YoutubeError> {
        self.invoke_with_audio_marker(operation, &mut None).await
    }

    pub(super) async fn invoke_with_audio_marker<T: DeserializeOwned>(
        &self,
        operation: Operation<'_>,
        audio_finished: &mut Option<Instant>,
    ) -> Result<T, YoutubeError> {
        ytd::Cli {
            executable: self.executable.clone(),
            temp_root: self.temp_root.clone(),
            invocations: self.invocations.clone(),
            policy: self.policy.clone(),
        }
        .invoke_with_audio_marker(operation, audio_finished)
        .await
        .map_err(|error| match error {
            ytd::Error::Updating | ytd::Error::Busy(_) => YoutubeError::Updating,
            ytd::Error::Cancelled => Cancelled,
            ytd::Error::InvalidResponse => InvalidResponse,
            ytd::Error::TemporaryFiles => TemporaryFiles,
            ytd::Error::DependencyUnavailable => YoutubeError::DependencyUnavailable,
            ytd::Error::RequestFailed => YoutubeError::RequestFailed,
            ytd::Error::TranscriptFailed => YoutubeError::TranscriptFailed,
            ytd::Error::Remote(error, transcript) => error.reason(if transcript {
                YoutubeError::TranscriptFailed
            } else {
                YoutubeError::RequestFailed
            }),
        })
    }
}

fn restriction(message: &str) -> Option<super::Restriction> {
    use super::Restriction;
    let has = |markers: &[&str]| markers.iter().any(|s| message.contains(s));
    if has(&["http error 429", "http 429"]) {
        Some(Restriction::Http429)
    } else if has(&["too many requests", "rate limit"]) {
        Some(Restriction::RateLimit)
    } else if has(&[
        "verify you are human",
        "confirm you're not a bot",
        "confirm you’re not a bot",
        "人机验证",
    ]) {
        Some(Restriction::HumanVerification)
    } else if has(&["sign in", "login required", "需要登录"]) {
        Some(Restriction::LoginRequired)
    } else if message.contains("平台限制了访问") {
        Some(Restriction::Unknown)
    } else {
        None
    }
}

impl CliError {
    fn reason(&self, fallback: YoutubeError) -> YoutubeError {
        use super::YoutubeError::{
            AccessRestricted, AudioIncomplete, AudioLanguageUnconfirmed, Cancelled,
            DependencyUnavailable, IdentityMismatch, ModelPreparationFailed, ModelUnavailable,
            NoAudioOnly, NotPublished, TranscriptionFailed, TranscriptionIncomplete,
            TranscriptionLanguageMismatch, UnconfirmedVideo, UnsupportedVideo,
        };
        let message = self
            .message
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if message.contains("cookies 文件不存在或不可读") {
            return YoutubeError::CookiesUnavailable;
        }
        match self.detail.as_deref() {
            Some("unsupported_video") => UnsupportedVideo,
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
                AccessRestricted(restriction(&message).unwrap_or(super::Restriction::Unknown))
            }
            _ if self.code == "MISSING_DEPENDENCY" => DependencyUnavailable,
            _ if self.code == "CANCELLED" => Cancelled,
            // list/info report the remote diagnostic in message, not in detail.
            _ if self.code == "EXECUTION_FAILED" && self.detail.is_none() => {
                if [
                    "private video",
                    "members-only",
                    "members only",
                    "join this channel to get access",
                    "私人视频",
                    "会员专属",
                ]
                .iter()
                .any(|s| message.contains(s))
                {
                    YoutubeError::PrivateOrMembersOnly
                } else if let Some(reason) = restriction(&message) {
                    AccessRestricted(reason)
                } else {
                    fallback
                }
            }
            _ => fallback,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_cookies_do_not_expose_the_path() {
        let error = CliError {
            code: "INVALID_ARGUMENT".into(),
            detail: None,
            message: Some("Cookies 文件不存在或不可读：/private/example.txt".into()),
        }
        .reason(YoutubeError::RequestFailed);
        assert_eq!(error, YoutubeError::CookiesUnavailable);
        assert!(!error.to_string().contains("private"));
    }

    #[test]
    fn access_diagnostics_keep_only_the_classified_cause() {
        use crate::models::youtube::Restriction::*;
        for (message, expected) in [
            ("HTTP Error 429: Too Many Requests", Http429),
            ("rate limit exceeded", RateLimit),
            ("Sign in to confirm you’re not a bot", HumanVerification),
            ("Login required", LoginRequired),
            ("平台限制了访问", Unknown),
        ] {
            let error = CliError {
                code: "EXECUTION_FAILED".into(),
                detail: None,
                message: Some(format!("{message} secret")),
            }
            .reason(YoutubeError::RequestFailed);
            assert_eq!(error, YoutubeError::AccessRestricted(expected));
            assert!(!error.to_string().contains("secret"));
        }
    }
}
