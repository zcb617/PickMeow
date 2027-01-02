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
                    Err(BilibiliError::PrivateOrMembersOnly | BilibiliError::UnsupportedVideo) => {
                        self.skipped_private = true;
                        return Ok(None);
                    }
                    Err(BilibiliError::VideoUnavailable) => return Ok(None),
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

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::{
        scan_with, ArchivedPublication, BilibiliError, ChannelScan, Cli, HashMap, RequestHooks,
        ScanContext, ScanIssue,
    };
    use crate::models::ImportResult;
    use serde_json::{json, Value};
    use std::{fs, os::unix::fs::PermissionsExt};

    const FIRST: &str = "BV0000000001";
    const EXCLUDED: &str = "BV0000000002";

    fn fixture(detail: &str, include_normal: bool) -> ImportResult<(tempfile::TempDir, Cli)> {
        let root = tempfile::tempdir()?;
        let executable = root.path().join("ytd");
        fs::write(
            &executable,
            "#!/usr/bin/python3\nimport json,pathlib,sys\nroot=pathlib.Path(__file__).parent\nreplies=json.loads((root/'replies.json').read_text())\nreply=replies['list'] if sys.argv[1]=='list' else replies[sys.argv[2].rsplit('/',1)[-1]]\nprint(json.dumps(reply))\nsys.exit(0 if reply['ok'] else 1)\n",
        )?;
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700))?;
        let mut ids = vec![EXCLUDED];
        if include_normal {
            ids.push(FIRST);
        }
        let mut replies = json!({
            "list": {"ok": true, "data": {
                "url": "https://space.bilibili.com/123/video",
                "count": ids.len(),
                "entries": ids.iter().map(|id| json!({
                    "id": id, "url": format!("https://www.bilibili.com/video/{id}")
                })).collect::<Vec<_>>()
            }}
        });
        replies[EXCLUDED] = json!({"ok": false, "error": {
            "code": "EXECUTION_FAILED", "detail": detail,
            "message": "remote diagnostic /private/cookies.txt"
        }});
        replies[FIRST] = json!({"ok": true, "data": {
            "id": FIRST, "uploader_id": "123", "uploader": "合成UP主",
            "title": "合成视频", "webpage_url": format!("https://www.bilibili.com/video/{FIRST}"),
            "upload_date": "20260102", "part_count": 1
        }});
        fs::write(root.path().join("replies.json"), replies.to_string())?;
        fs::create_dir(root.path().join("temp"))?;
        let cli = Cli {
            executable,
            temp_root: root.path().join("temp"),
            ..Cli::default()
        };
        Ok((root, cli))
    }

    async fn scan(
        cli: &Cli,
        expected_channel_id: Option<&str>,
        archived: &HashMap<String, ArchivedPublication>,
    ) -> Result<ChannelScan, BilibiliError> {
        scan_with(
            cli,
            "https://space.bilibili.com/123",
            ScanContext {
                progress: |_| {},
                expected_channel_id,
                window: "2026-01-01".parse().unwrap()..="2026-01-03".parse().unwrap(),
                observed: &mut HashMap::new(),
                archived,
            },
            async || true,
            &RequestHooks {
                before: async || true,
                finished: async |_| Ok(false),
            },
        )
        .await
    }

    #[tokio::test]
    async fn unavailable_private_and_unsupported_entries_do_not_break_confirmed_scan(
    ) -> ImportResult<()> {
        for detail in [
            "video_unavailable",
            "private_or_members_only",
            "unsupported_video",
        ] {
            let (_root, cli) = fixture(detail, true)?;
            let result = scan(&cli, None, &HashMap::new()).await?;
            assert!(result.complete, "{detail}: {result:?}");
            assert!(result.issues.is_empty());
            assert_eq!(result.channel_id.as_deref(), Some("123"));
            assert_eq!(result.videos.len(), 1);
            assert_eq!(result.videos[0].video_id, FIRST);
        }
        Ok(())
    }

    #[tokio::test]
    async fn unavailable_entry_does_not_break_scan_confirmed_by_archived_video() -> ImportResult<()>
    {
        let (root, cli) = fixture("video_unavailable", true)?;
        let mut replies: Value =
            serde_json::from_slice(&fs::read(root.path().join("replies.json"))?)?;
        replies[FIRST] = json!({"ok": false, "error": {"code": "UNEXPECTED_INFO_REQUEST"}});
        fs::write(root.path().join("replies.json"), replies.to_string())?;
        let archived = HashMap::from([(
            FIRST.into(),
            ArchivedPublication {
                channel_id: "123".into(),
                published: "2026-01-02".parse()?,
            },
        )]);
        let result = scan(&cli, Some("123"), &archived).await?;
        assert!(result.complete, "{result:?}");
        assert!(result.issues.is_empty());
        assert!(result.archived_in_window);
        assert!(result.videos.is_empty());
        assert_eq!(result.channel_id.as_deref(), Some("123"));
        Ok(())
    }

    #[tokio::test]
    async fn all_unavailable_without_confirmed_video_never_completes() -> ImportResult<()> {
        let (_root, cli) = fixture("video_unavailable", false)?;
        for expected in [None, Some("123")] {
            let result = scan(&cli, expected, &HashMap::new()).await?;
            assert!(!result.complete);
            assert!(result.channel_id.is_none());
            assert!(result.videos.is_empty());
            assert_eq!(
                result.issues,
                vec![ScanIssue {
                    video_id: None,
                    reason: BilibiliError::IncompleteList,
                }]
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn all_private_or_unsupported_keeps_existing_skip_behavior() -> ImportResult<()> {
        for detail in ["private_or_members_only", "unsupported_video"] {
            let (_root, cli) = fixture(detail, false)?;
            for expected in [None, Some("123")] {
                let result = scan(&cli, expected, &HashMap::new()).await?;
                assert!(result.complete, "{detail}: {result:?}");
                assert!(result.issues.is_empty());
                assert_eq!(result.channel_id.as_deref(), expected);
                assert!(result.videos.is_empty());
            }
        }
        Ok(())
    }
}
