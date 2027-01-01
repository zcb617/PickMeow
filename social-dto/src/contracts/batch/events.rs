use super::{BatchReview, Browser, Event, JsInteger, Outcome, Trigger};
use crate::contracts::{AuthorProgressDto, AuthorReportDto};
use serde::Serialize;

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct BatchSummary {
    stopped: bool,
    failed: JsInteger,
}

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum BatchEvent {
    Start {
        trigger: Trigger,
        specified: bool,
        handles: Vec<String>,
        to: JsInteger,
        browser: Browser,
    },
    Working {
        handle: String,
        retry: bool,
        progress: Option<AuthorProgressDto>,
    },
    Attempt {
        handle: String,
        retry: bool,
        outcome: Outcome,
        message: Option<String>,
        report: Option<AuthorReportDto>,
    },
    Review {
        progress: BatchReview,
    },
    Paused {
        reason: String,
    },
    BrowserWaiting {
        waiting: bool,
    },
    PostsBrowserWaiting {
        waiting: bool,
    },
    Finished {
        summary: BatchSummary,
    },
    Aborted {
        message: String,
    },
    ScheduleError {
        message: String,
    },
    PostsChanged {
        error: Option<String>,
    },
    BilibiliChanged {
        error: Option<String>,
    },
    YoutubeChanged {
        error: Option<String>,
    },
    // A delivery error is not evidence that the underlying job stopped.
    ProgressError {
        message: String,
    },
}

impl TryFrom<Event> for BatchEvent {
    type Error = &'static str;

    fn try_from(event: Event) -> Result<Self, Self::Error> {
        Ok(match event {
            Event::Start {
                trigger,
                specified,
                handles,
                to,
                browser,
            } => Self::Start {
                trigger,
                specified,
                handles,
                to: to.try_into()?,
                browser,
            },
            Event::Working {
                handle,
                retry,
                progress,
            } => Self::Working {
                handle,
                retry,
                progress: progress.map(AuthorProgressDto::try_from).transpose()?,
            },
            Event::Attempt {
                handle,
                retry,
                outcome,
                message,
                report,
            } => Self::Attempt {
                handle,
                retry,
                outcome,
                message,
                report: report.map(|r| AuthorReportDto::try_from(*r)).transpose()?,
            },
            Event::Review { progress } => Self::Review {
                progress: progress.try_into()?,
            },
            Event::Paused { reason } => Self::Paused { reason },
            Event::BrowserWaiting { waiting } => Self::BrowserWaiting { waiting },
            Event::PostsBrowserWaiting { waiting } => Self::PostsBrowserWaiting { waiting },
            Event::Finished { summary } => Self::Finished {
                summary: BatchSummary {
                    stopped: summary.stopped,
                    failed: summary.failed.try_into()?,
                },
            },
            Event::Aborted { message } => Self::Aborted { message },
            Event::ScheduleError { message } => Self::ScheduleError { message },
            Event::PostsChanged { error } => Self::PostsChanged { error },
            Event::YoutubeChanged { error } => Self::YoutubeChanged { error },
            Event::BilibiliChanged { error } => Self::BilibiliChanged { error },
        })
    }
}
