use super::cli::{Cli, Operation};
use super::wire::query_info;
use super::YtdPolicy;
use super::{valid_channel_id, valid_video_id};
use super::{
    BilibiliError, ChannelScan, Eligibility, RequestEnd, RequestHooks, ScanIssue, VideoInfo,
};
use chrono::NaiveDate;
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    ops::RangeInclusive,
};
const INITIAL_LIMIT: usize = 10;

#[derive(Deserialize)]
struct ListReply {
    url: String,
    count: usize,
    entries: Vec<ListEntry>,
}

#[derive(Deserialize)]
struct ListEntry {
    id: Option<String>,
    url: Option<String>,
}

impl ListEntry {
    fn video_id(&self) -> Result<Option<&str>, BilibiliError> {
        let id = self
            .id
            .as_deref()
            .filter(|id| valid_video_id(id))
            .ok_or(BilibiliError::InvalidResponse)?;
        if let Some(url) = &self.url {
            if super::parse_video_link(url).is_err() {
                return Ok(None);
            }
        }
        Ok(Some(id))
    }
}

async fn list(cli: &Cli, url: &str, limit: usize) -> Result<Vec<ListEntry>, BilibiliError> {
    let data: ListReply = cli.invoke(Operation::List { url, limit }).await?;
    if data.url != url || data.count != data.entries.len() || data.count > limit {
        return Err(BilibiliError::InvalidResponse);
    }
    Ok(data.entries)
}

impl ChannelScan {
    fn issue(&mut self, video_id: Option<&str>, reason: BilibiliError) {
        self.issues.push(ScanIssue {
            video_id: video_id.map(str::to_owned),
            reason,
        });
    }
}

pub(crate) struct ArchivedPublication {
    pub channel_id: String,
    pub published: NaiveDate,
}

pub(crate) struct ScanContext<'a, F> {
    pub progress: F,
    pub expected_channel_id: Option<&'a str>,
    pub window: RangeInclusive<NaiveDate>,
    pub observed: &'a mut HashMap<String, VideoInfo>,
    pub archived: &'a HashMap<String, ArchivedPublication>,
}

struct Discovery<'a> {
    skipped_private: bool,
    handle: &'a str,
    expected_channel_id: Option<&'a str>,
    window: RangeInclusive<NaiveDate>,
    seen: HashSet<String>,
    observed: &'a mut HashMap<String, VideoInfo>,
    archived: &'a HashMap<String, ArchivedPublication>,
    ambiguous_owner: bool,
    scan: ChannelScan,
}

impl Discovery<'_> {
    async fn visit(
        &mut self,
        entry: &ListEntry,
        cli: &Cli,
        requests: &RequestHooks<
            impl AsyncFn() -> bool,
            impl AsyncFn(RequestEnd) -> Result<bool, BilibiliError>,
        >,
    ) -> Result<Option<NaiveDate>, BilibiliError> {
        let id = match entry.video_id() {
            Ok(Some(id)) => id,
            Ok(None) => return Ok(None),
            Err(err) => {
                self.scan
                    .issue(entry.id.as_deref().filter(|id| valid_video_id(id)), err);
                return Ok(None);
            }
        };
        if !self.seen.insert(id.to_owned()) {
            return Ok(None);
        }
        let video = match self.observed.get(id) {
            Some(info) => info.clone(),
            None => {
                if let Some(archived) = self.archived.get(id).filter(|entry| {
                    !self.ambiguous_owner
                        && self.expected_channel_id.or(self.scan.channel_id.as_deref())
                            == Some(entry.channel_id.as_str())
                }) {
                    if self.scan.channel_id.is_none() {
                        self.scan.channel_id = Some(archived.channel_id.clone());
                    }
                    self.scan.archived_in_window |= self.window.contains(&archived.published);
                    return Ok(Some(archived.published));
                }
                match requests
                    .request(
                        async || query_info(cli, &super::video_url(id)?).await,
                        |_| None,
                    )
                    .await
                {
                    Ok(video) => video,
                    Err(BilibiliError::PrivateOrMembersOnly) => {
                        self.skipped_private = true;
                        return Ok(None);
                    }
                    Err(BilibiliError::Cancelled) => return Err(BilibiliError::Cancelled),
                    Err(err) => {
                        self.scan.issue(Some(id), err);
                        return Ok(None);
                    }
                }
            }
        };
        if self
            .expected_channel_id
            .or(self.scan.channel_id.as_deref())
            .is_some_and(|known| known != video.channel_id)
            || video.channel_id != self.handle
        {
            self.ambiguous_owner |= self.expected_channel_id.is_none();
            self.scan.issue(Some(id), BilibiliError::IdentityMismatch);
            return Ok(None);
        }
        if self.scan.channel_id.is_none() {
            self.scan.channel_id = Some(video.channel_id.clone());
        }
        if matches!(
            video.eligibility,
            Eligibility::Unsupported | Eligibility::NotPublished
        ) {
            return Ok(None);
        }
        let Some(published) = video
            .published_date
            .as_deref()
            .and_then(|date| date.parse().ok())
        else {
            self.scan
                .issue(Some(id), BilibiliError::PublicationTimeMissing);
            return Ok(None);
        };
        // Share successful detail lookups with this run's channel retry and metric review.
        self.observed
            .entry(id.to_owned())
            .or_insert_with(|| video.clone());
        if self.window.contains(&published) {
            self.scan.videos.push(video);
        }
        Ok(Some(published))
    }

    fn finish(mut self, covered: bool) -> ChannelScan {
        if self.ambiguous_owner {
            self.scan.channel_id = None;
            self.scan.videos.clear();
        }
        if self.skipped_private
            && self.scan.channel_id.is_none()
            && self.scan.issues.is_empty()
            && covered
        {
            self.scan.channel_id = self.expected_channel_id.map(str::to_owned);
            self.scan.complete = true;
            return self.scan;
        }
        if self.scan.issues.is_empty() && (!covered || self.scan.channel_id.is_none()) {
            self.scan.issue(None, BilibiliError::IncompleteList);
        }
        self.scan.complete =
            covered && self.scan.channel_id.is_some() && self.scan.issues.is_empty();
        self.scan
    }
}

pub(super) async fn scan_with(
    cli: &Cli,
    profile_url: &str,
    context: ScanContext<'_, impl FnMut(usize)>,
    mut ready: impl AsyncFnMut() -> bool,
    requests: &RequestHooks<
        impl AsyncFn() -> bool,
        impl AsyncFn(RequestEnd) -> Result<bool, BilibiliError>,
    >,
) -> Result<ChannelScan, BilibiliError> {
    let ScanContext {
        mut progress,
        expected_channel_id,
        window,
        observed,
        archived,
    } = context;
    let from = *window.start();
    let through = *window.end();
    if from > through {
        return Err(BilibiliError::InvalidWindow);
    }
    if expected_channel_id.is_some_and(|id| !valid_channel_id(id)) {
        return Err(BilibiliError::InvalidChannel);
    }
    let (handle, profile) = super::profile(profile_url)?;
    let url = format!("{profile}/video");
    let handle = handle.to_lowercase();
    let mut discovery = Discovery {
        skipped_private: false,
        handle: &handle,
        expected_channel_id,
        window,
        seen: HashSet::new(),
        observed,
        archived,
        ambiguous_owner: false,
        scan: ChannelScan::default(),
    };
    progress(0);
    let mut limit = INITIAL_LIMIT;
    let covered = 'listing: loop {
        if !ready().await {
            return Err(BilibiliError::Cancelled);
        }
        let entries = match requests
            .request(async || list(cli, &url, limit).await, |_| None)
            .await
        {
            Ok(entries) => entries,
            Err(err) if limit == INITIAL_LIMIT || err == BilibiliError::Cancelled => {
                return Err(err);
            }
            Err(err) => {
                discovery.scan.issue(None, err);
                break false;
            }
        };
        if entries.is_empty() && limit == INITIAL_LIMIT {
            return Ok(ChannelScan {
                channel_id: expected_channel_id.map(str::to_owned),
                complete: true,
                ..ChannelScan::default()
            });
        }
        // The list may move while the limit grows. Deduplicate by ID, not position.
        for entry in &entries {
            if !ready().await {
                return Err(BilibiliError::Cancelled);
            }
            let before = discovery.scan.videos.len();
            let published = discovery.visit(entry, cli, requests).await?;
            if discovery.scan.videos.len() != before {
                progress(discovery.scan.videos.len());
            }
            // The window cutoff relies on the Videos tab's default latest-first order, not a ytd guarantee.
            if published.is_some_and(|day| day < from) {
                break 'listing true;
            }
        }
        if entries.len() < limit {
            break true;
        }
        let Some(next) = limit.checked_mul(2) else {
            break false;
        };
        limit = next;
    };
    Ok(discovery.finish(covered))
}

/// Scans the Videos tab for published dates within the inclusive local calendar-day window.
pub(crate) async fn scan_with_policy(
    profile_url: &str,
    context: ScanContext<'_, impl FnMut(usize)>,
    ready: impl AsyncFnMut() -> bool,
    requests: &RequestHooks<
        impl AsyncFn() -> bool,
        impl AsyncFn(RequestEnd) -> Result<bool, BilibiliError>,
    >,
    policy: &YtdPolicy,
) -> Result<ChannelScan, BilibiliError> {
    scan_with(
        &Cli::with_policy(policy.clone()),
        profile_url,
        context,
        ready,
        requests,
    )
    .await
}
