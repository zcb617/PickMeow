#![cfg(unix)]

use super::super::{channel_videos_url, is_youtube_link, parse_video_link, video_url};
use super::cli::Cli;
use super::scan;
use super::wire::{query_info, query_transcript};
use super::{
    ArchivedPublication, Eligibility, RequestEnd, RequestHooks, ScanContext, YoutubeError,
};
use chrono::{Days, NaiveDate};
use serde_json::{json, Value};
use std::{collections::HashMap, fs, os::unix::fs::PermissionsExt, time::Duration};
use tempfile::TempDir;

async fn scan_with(
    cli: &Cli,
    url: &str,
    channel: Option<&str>,
    window: std::ops::RangeInclusive<NaiveDate>,
) -> Result<super::ChannelScan, YoutubeError> {
    scan::scan_with(
        cli,
        url,
        ScanContext {
            progress: |_| {},
            expected_channel_id: channel,
            window,
            observed: &mut HashMap::new(),
            archived: &HashMap::new(),
        },
        async || true,
        &unpaced(),
    )
    .await
}

fn unpaced(
) -> RequestHooks<impl AsyncFn() -> bool, impl AsyncFn(RequestEnd) -> Result<bool, YoutubeError>> {
    RequestHooks {
        before: async || true,
        finished: async |_| Ok(false),
    }
}

const VIDEO: &str = "aBcDeFgHiJ1";
const CHANNEL: &str = "UCabcdefghijklmnopqrstuv";
const OTHER: &str = "UCbcdefghijklmnopqrstuvw";
const PROFILE: &str = "https://www.youtube.com/@synthetic";

const FAKE_YTD: &str = r#"#!/usr/bin/env python3
import json, os, pathlib, sys, time

here = pathlib.Path(__file__).parent
fixtures = json.loads((here / 'fixtures.json').read_text())
a = sys.argv[1:]
assert a[-1] == '--json'
action, url = a[:2]
record = None
if action == 'list':
    assert url == 'https://www.youtube.com/@synthetic/videos', a
    assert len(a) == 5 and a[2] == '--limit', a
    record = fixtures['list'][a[3]]
elif action == 'info':
    assert len(a) == 3, a
    assert url.startswith('https://www.youtube.com/watch?v='), a
    record = fixtures['info'][url[-11:]]
elif action == 'download':
    assert a[5:] == ['--cpu', '--json'] and a[2:4] == ['--transcript-only', '-o'], a
    assert url.startswith('https://www.youtube.com/watch?v='), a
    output = pathlib.Path(a[4])
    assert output == pathlib.Path(os.environ['TMPDIR']) and output.is_absolute(), a
    record = fixtures['download'][url[-11:]]
    (output / 'temporary-audio.marker').write_text('local-only')
else:
    raise AssertionError(a)
with (here / 'calls.jsonl').open('a') as f:
    f.write(json.dumps(a) + '\n')
(here / 'last.pid').write_text(str(os.getpid()))
if record.get('delay'):
    time.sleep(record['delay'])
if record.get('stderr'):
    print(record['stderr'], file=sys.stderr)
print(json.dumps(record['response'], ensure_ascii=False), flush=True)
if record.get('extra'):
    print(record['extra'], flush=True)
sys.exit(record.get('status', 0))
"#;

struct Fake {
    root: TempDir,
    cli: Cli,
}

impl Fake {
    fn new(fixtures: Value) -> Self {
        let root = tempfile::tempdir().unwrap();
        let executable = root.path().join("ytd");
        fs::write(&executable, FAKE_YTD).unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(root.path().join("fixtures.json"), fixtures.to_string()).unwrap();
        let temp_root = root.path().join("scratch");
        fs::create_dir(&temp_root).unwrap();
        Self {
            root,
            cli: Cli {
                executable,
                temp_root,
                invocations: Default::default(),
                policy: Default::default(),
            },
        }
    }

    fn calls(&self) -> Vec<Vec<String>> {
        let log = self.root.path().join("calls.jsonl");
        fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn scratch_is_empty(&self) -> bool {
        self.cli.temp_root.read_dir().unwrap().next().is_none()
    }
}

fn reply(data: Value) -> Value {
    json!({"response": {"ok": true, "data": data}})
}

fn info_data(id: &str, timestamp: Option<i64>) -> Value {
    json!({
        "id": id,
        "webpage_url": video_url(id).unwrap(),
        "title": "离线视频",
        "duration": 30.5,
        "upload_date": "20201203",
        "timestamp": timestamp,
        "channel": "合成频道",
        "channel_id": CHANNEL,
        "channel_url": format!("https://www.youtube.com/channel/{CHANNEL}"),
        "uploader_id": "@synthetic",
        "view_count": 9_007_199_254_740_993_u64,
        "like_count": null,
        "comment_count": 0,
        "thumbnail": format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg?tracking=yes"),
        "live_status": "not_live"
    })
}

fn info_on(id: &str, upload_date: &str) -> Value {
    let mut data = info_data(id, None);
    data["upload_date"] = json!(upload_date);
    data
}

fn december(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2020, 12, day).unwrap()
}

fn transcript_data(source: &str) -> Value {
    json!({
        "videoId": VIDEO,
        "channelId": CHANNEL,
        "channelName": "合成频道",
        "title": "本地模拟",
        "url": video_url(VIDEO).unwrap(),
        "publishedDate": "2020-12-03",
        "observedMs": 1_609_999_999_999_i64,
        "durationSeconds": 10_800,
        "viewCount": 0,
        "commentCount": 1,
        "thumbnailUrl": format!("https://img.youtube.com/vi/{VIDEO}/hqdefault.jpg"),
        "language": "zh-Hans",
        "source": source,
        "text": " 原文  换行\n保留标点！",
        "segments": [
            {"startMs": 0, "endMs": 300, "text": " 原文", "offsets": [{"offsetMs": 0, "text": "原文"}]},
            {"startMs": 305, "endMs": null, "text": "  换行", "append": true},
            {"startMs": null, "endMs": null, "text": "保留标点！"}
        ],
        "transcript_path": "/should/not/be/read.txt",
        "transcript_json_path": "/should/not/be/read.json"
    })
}

#[test]
fn video_links_are_normalized_and_explicit_types_are_rejected() {
    let canonical = format!("https://www.youtube.com/watch?v={VIDEO}");
    for input in [
        canonical.clone(),
        format!("http://youtu.be/{VIDEO}?t=1"),
        format!("https://m.youtube.com/watch?list=some&v={VIDEO}#x"),
    ] {
        assert!(is_youtube_link(&input));
        assert_eq!(parse_video_link(&input).unwrap(), VIDEO);
    }
    assert_eq!(video_url(VIDEO).unwrap(), canonical);
    for route in ["shorts", "live", "playlist", "post", "community"] {
        assert_eq!(
            parse_video_link(&format!("https://www.youtube.com/{route}/{VIDEO}")),
            Err(YoutubeError::UnsupportedVideo)
        );
    }
    for input in [
        format!("https://www.youtube.com/watch?v={VIDEO}&v={VIDEO}"),
        format!("https://user@www.youtube.com/watch?v={VIDEO}"),
        format!("https://@www.youtube.com/watch?v={VIDEO}"),
        format!("https://www.youtube.com:8100/watch?v={VIDEO}"),
        format!("https://www.youtube.com.evil.invalid/watch?v={VIDEO}"),
        format!("file://www.youtube.com/watch?v={VIDEO}"),
        format!("https://youtu.be/{VIDEO}/other"),
        format!("https://youtu.be/{VIDEO}\n/path"),
        VIDEO.to_owned(),
    ] {
        assert_eq!(
            parse_video_link(&input),
            Err(YoutubeError::InvalidLink),
            "{input}"
        );
    }
    assert_eq!(video_url("../id"), Err(YoutubeError::InvalidLink));
    use crate::platforms::youtube::channel_url;
    assert_eq!(
        channel_url(CHANNEL).unwrap(),
        format!("https://www.youtube.com/channel/{CHANNEL}")
    );
    assert_eq!(channel_url("../id"), Err(YoutubeError::InvalidLink));
    assert_eq!(
        channel_videos_url("https://m.youtube.com/@%E6%B5%8B%E8%AF%95/videos/?a=1").unwrap(),
        (
            "测试".into(),
            "https://www.youtube.com/@%E6%B5%8B%E8%AF%95/videos".into()
        )
    );
    assert_eq!(
        channel_videos_url("https://www.youtube.com/@synthetic/shorts"),
        Err(YoutubeError::InvalidChannel)
    );
}

#[tokio::test]
async fn ytd_info_preserves_exact_interactions_and_never_guesses_type_from_duration() {
    let fixture =
        Fake::new(json!({"info": {(VIDEO): reply(info_data(VIDEO, Some(1_609_999_990)))}}));
    let info = query_info(&fixture.cli, VIDEO).await.unwrap();
    assert_eq!(info.eligibility, Eligibility::Unconfirmed);
    assert_eq!(info.published_ms, Some(1_609_999_990_000));
    assert_eq!(info.published_date.as_deref(), Some("2020-12-03"));
    assert_eq!(info.duration_seconds, Some(30.5));
    assert_eq!(info.metrics.view_count, Some(9_007_199_254_740_993));
    assert_eq!(info.metrics.comment_count, Some(0));
    assert_eq!(info.metrics.like_count, None);
    assert_eq!(info.channel_handle_key.as_deref(), Some("synthetic"));
    assert_eq!(
        fixture.calls(),
        [vec![
            "info".to_owned(),
            video_url(VIDEO).unwrap(),
            "--json".to_owned()
        ]]
    );
    assert!(fixture.scratch_is_empty());
}

#[tokio::test]
async fn cover_uses_the_url_as_returned_including_query_parameters() {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://{}/custom/cover?token=a%2Fb&size=1",
        listener.local_addr().unwrap()
    );
    let mut data = info_data(VIDEO, None);
    data["thumbnail"] = json!(url);
    let fixture = Fake::new(json!({"info": {(VIDEO): reply(data)}}));
    let info = query_info(&fixture.cli, VIDEO).await.unwrap();
    assert_eq!(info.thumbnail_url.as_ref(), Some(&url));
    let worker = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut lines = BufReader::new(&socket).lines();
        let request = lines.next().unwrap().unwrap();
        for line in lines {
            if line.unwrap().is_empty() {
                break;
            }
        }
        let mut bytes = b"GIF89a".to_vec();
        bytes.resize(2 * 1024 * 1024 + 1, 0);
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
            bytes.len()
        )
        .unwrap();
        socket.write_all(&bytes).unwrap();
        request
    });
    let bytes = super::cover(&info).await.unwrap();
    assert_eq!(bytes.len(), 2 * 1024 * 1024 + 1);
    assert_eq!(
        worker.join().unwrap(),
        "GET /custom/cover?token=a%2Fb&size=1 HTTP/1.1"
    );
}

#[tokio::test]
async fn ytd_info_uses_only_valid_public_handles_not_display_names() {
    for (uploader_id, expected) in [
        ("@SynTheTic", Some("synthetic")),
        ("@has/slash", None),
        ("synthetic", None),
        (CHANNEL, None),
    ] {
        let mut info = info_data(VIDEO, None);
        info["uploader_id"] = json!(uploader_id);
        let fixture = Fake::new(json!({"info": {(VIDEO): reply(info)}}));
        let video = query_info(&fixture.cli, VIDEO).await.unwrap();
        assert_eq!(video.channel_id, CHANNEL);
        assert_eq!(video.channel_handle_key.as_deref(), expected);
    }
}

#[tokio::test]
async fn ytd_transcript_preserves_text_and_timing_and_does_not_read_returned_paths() {
    for source in ["manual", "automatic", "whisper", "other"] {
        let fixture = Fake::new(json!({"download": {(VIDEO): reply(transcript_data(source))}}));
        let result = query_transcript(&fixture.cli, VIDEO, Some(CHANNEL), false)
            .await
            .unwrap();
        assert_eq!(result.language.as_deref(), Some("zh-Hans"));
        assert_eq!(result.text, " 原文  换行\n保留标点！");
        assert_eq!(result.segments[0].start_ms, Some(0));
        assert_eq!(result.segments[0].offsets[0].offset_ms, 0);
        assert_eq!(result.segments[1].end_ms, None);
        assert!(result.segments[1].append);
        assert_eq!(result.segments[2].start_ms, None);
        assert_eq!(result.video.published_ms, None);
        assert_eq!(result.video.published_date.as_deref(), Some("2020-12-03"));
        assert_eq!(result.video.eligibility, Eligibility::Normal);
        assert_eq!(result.video.metrics.view_count, Some(0));
        assert_eq!(result.video.metrics.like_count, None);
        assert_eq!(fixture.calls().len(), 1);
        assert!(fixture.scratch_is_empty());
    }
}

#[tokio::test]
async fn publication_date_is_not_derived_from_a_timestamp() {
    let mut info = info_data(VIDEO, Some(1_609_459_800));
    info["upload_date"] = Value::Null;
    let mut transcript = transcript_data("manual");
    transcript["publishedDate"] = Value::Null;
    transcript["publishedMs"] = json!(1_609_459_800_000_i64);
    let fixture = Fake::new(json!({
        "info": {(VIDEO): reply(info)},
        "download": {(VIDEO): reply(transcript)}
    }));
    let info = query_info(&fixture.cli, VIDEO).await.unwrap();
    assert_eq!(info.published_date, None);
    assert_eq!(
        query_transcript(&fixture.cli, VIDEO, Some(CHANNEL), false).await,
        Err(YoutubeError::InvalidResponse)
    );
}

#[tokio::test]
async fn ytd_rejects_wrong_identity_incomplete_results_and_disagreed_exit_status() {
    let original = transcript_data("manual");
    let mut wrong_id = original.clone();
    wrong_id["videoId"] = json!("xBcDeFgHiJ1");
    let mut no_text = original.clone();
    no_text["text"] = json!("  ");
    let mut bad_timing = original.clone();
    bad_timing["segments"][0]["endMs"] = json!(-1);
    let mut no_date = original.clone();
    no_date["publishedDate"] = json!("2020-02-30");
    for (record, expected_channel, error) in [
        (reply(wrong_id), None, YoutubeError::IdentityMismatch),
        (
            reply(original.clone()),
            Some(OTHER),
            YoutubeError::IdentityMismatch,
        ),
        (reply(no_text), None, YoutubeError::InvalidResponse),
        (reply(bad_timing), None, YoutubeError::InvalidResponse),
        (reply(no_date), None, YoutubeError::InvalidResponse),
        (
            json!({"response": reply(original.clone())["response"], "extra": "second object"}),
            None,
            YoutubeError::InvalidResponse,
        ),
        (
            json!({"response": reply(original)["response"], "status": 1}),
            None,
            YoutubeError::InvalidResponse,
        ),
    ] {
        let fixture = Fake::new(json!({"download": {(VIDEO): record}}));
        assert_eq!(
            query_transcript(&fixture.cli, VIDEO, expected_channel, false).await,
            Err(error)
        );
        assert!(fixture.scratch_is_empty());
    }
}

#[tokio::test]
async fn ytd_structured_errors_are_safe_and_clean_up_temporary_files() {
    for (detail, expected) in [
        ("unsupported_video", YoutubeError::UnsupportedVideo),
        ("not_published", YoutubeError::NotPublished),
        ("video_unconfirmed", YoutubeError::UnconfirmedVideo),
        (
            "metadata_restricted",
            YoutubeError::AccessRestricted(super::Restriction::Unknown),
        ),
        (
            "subtitle_restricted",
            YoutubeError::AccessRestricted(super::Restriction::Unknown),
        ),
        (
            "audio_restricted",
            YoutubeError::AccessRestricted(super::Restriction::Unknown),
        ),
        ("identity_mismatch", YoutubeError::IdentityMismatch),
        ("model_unavailable", YoutubeError::ModelUnavailable),
        (
            "model_preparation_failed",
            YoutubeError::ModelPreparationFailed,
        ),
        ("no_audio_only", YoutubeError::NoAudioOnly),
        (
            "audio_language_unconfirmed",
            YoutubeError::AudioLanguageUnconfirmed,
        ),
        ("audio_duration_unconfirmed", YoutubeError::AudioIncomplete),
        ("audio_incomplete", YoutubeError::AudioIncomplete),
        ("transcription_failed", YoutubeError::TranscriptionFailed),
        (
            "transcription_incomplete",
            YoutubeError::TranscriptionIncomplete,
        ),
        (
            "transcription_language_mismatch",
            YoutubeError::TranscriptionLanguageMismatch,
        ),
        ("audio_timeout", YoutubeError::TimedOut),
        ("unknown", YoutubeError::TranscriptFailed),
    ] {
        let fixture = Fake::new(json!({"download": {(VIDEO): {
            "response": {"ok": false, "error": {"code": "EXECUTION_FAILED", "detail": detail, "message": "do not show this secret"}},
            "stderr": "do not show this secret",
            "status": 1
        }}}));
        let failure = query_transcript(&fixture.cli, VIDEO, None, false)
            .await
            .unwrap_err();
        assert_eq!(failure, expected);
        assert!(!failure.to_string().contains("secret"));
        assert!(fixture.scratch_is_empty());
    }
}

#[tokio::test]
async fn ytd_accepts_plain_text_and_keeps_independent_segments() {
    let mut data = transcript_data("manual");
    let fields = data.as_object_mut().unwrap();
    fields.remove("language");
    fields.remove("source");
    fields.insert("text".into(), json!("原文，保留标点。"));
    for segmented in [true, false] {
        if !segmented {
            data.as_object_mut().unwrap().remove("segments");
        }
        let fixture = Fake::new(json!({"download": {(VIDEO): reply(data.clone())}}));
        let result = query_transcript(&fixture.cli, VIDEO, None, false)
            .await
            .unwrap();
        assert_eq!(result.text, "原文，保留标点。");
        assert!(result.language.is_none());
        assert_eq!(!result.segments.is_empty(), segmented);
    }
}

#[tokio::test]
async fn shutdown_cancels_an_active_ytd_and_waits_for_process_and_temp_files() {
    let fixture = Fake::new(json!({"download": {(VIDEO): {
        "response": {"ok": true}, "delay": 30
    }}}));
    let invocations = fixture.cli.invocations.clone();
    let process = fixture.root.path().join("last.pid");
    let shutdown = async {
        let pid: i32 = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if let Some(pid) = fs::read_to_string(&process)
                    .ok()
                    .and_then(|p| p.parse().ok())
                {
                    break pid;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert!(!fixture.scratch_is_empty());
        assert!(
            tokio::task::spawn_blocking(move || invocations.shutdown(Duration::from_secs(5)))
                .await
                .unwrap()
        );
        unsafe extern "C" {
            fn kill(pid: i32, signal: i32) -> i32;
        }
        assert_eq!(unsafe { kill(pid, 0) }, -1, "ytd 子进程仍在运行");
        assert!(fixture.scratch_is_empty());
    };
    let (result, ()) = tokio::join!(query_transcript(&fixture.cli, VIDEO, None, false), shutdown);
    assert_eq!(result, Err(YoutubeError::Cancelled));
    assert_eq!(
        query_transcript(&fixture.cli, VIDEO, None, false).await,
        Err(YoutubeError::Cancelled)
    );
    assert_eq!(fixture.calls().len(), 1);
}

fn list_reply(ids: &[String]) -> Value {
    reply(json!({
        "url": format!("{PROFILE}/videos"),
        "count": ids.len(),
        "entries": ids.iter().map(|id| json!({"id": id, "url": video_url(id).unwrap(), "title": "条目", "duration": 30, "thumbnails": []})).collect::<Vec<_>>()
    }))
}

#[tokio::test]
async fn scan_checks_control_before_starting_the_next_video_lookup() {
    let second = "aBcDeFgHiJ2";
    let fixture = Fake::new(json!({
        "list": {"10": list_reply(&[VIDEO.into(), second.into()])},
        "info": {VIDEO: reply(info_on(VIDEO, "20201220"))}
    }));
    let mut checkpoints = 0;
    let scan = scan::scan_with(
        &fixture.cli,
        PROFILE,
        ScanContext {
            progress: |_| {},
            expected_channel_id: None,
            window: december(5)..=december(24),
            observed: &mut HashMap::new(),
            archived: &HashMap::new(),
        },
        async || {
            checkpoints += 1;
            checkpoints <= 2
        },
        &unpaced(),
    )
    .await;
    assert!(matches!(scan, Err(YoutubeError::Cancelled)));
    let calls = fixture.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0][0], "list");
    assert_eq!(calls[1][1], video_url(VIDEO).unwrap());
}

#[tokio::test]
async fn scan_grows_from_ten_deduplicates_and_includes_both_date_only_boundaries() {
    let mut ids = (0..23)
        .map(|i| format!("testVid{i:04}"))
        .collect::<Vec<_>>();
    ids[10] = ids[9].clone();
    let newest = NaiveDate::from_ymd_opt(2020, 12, 25).unwrap();
    let metadata = ids[..22]
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let days_ago = if i == 10 { 9 } else { i as u64 };
            let date = newest - Days::new(days_ago);
            (
                id.clone(),
                reply(info_on(id, &date.format("%Y%m%d").to_string())),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    let fixture = Fake::new(json!({
        "list": {"10": list_reply(&ids[..10]), "20": list_reply(&ids[..20]), "40": list_reply(&ids)},
        "info": metadata
    }));
    let scanned = scan_with(&fixture.cli, PROFILE, None, december(5)..=december(24))
        .await
        .unwrap();
    assert!(scanned.complete, "{:?}", scanned.issues);
    assert_eq!(scanned.channel_id.as_deref(), Some(CHANNEL));
    assert_eq!(
        scanned.videos.first().unwrap().published_date.as_deref(),
        Some("2020-12-24")
    );
    assert_eq!(
        scanned.videos.last().unwrap().published_date.as_deref(),
        Some("2020-12-05")
    );
    assert!(scanned
        .videos
        .iter()
        .all(|video| video.published_ms.is_none()));
    assert_eq!(scanned.videos.len(), 19);
    let calls = fixture.calls();
    assert_eq!(
        calls
            .iter()
            .filter(|call| call[0] == "list")
            .map(|call| call[3].as_str())
            .collect::<Vec<_>>(),
        ["10", "20", "40"]
    );
    assert_eq!(calls.iter().filter(|call| call[0] == "info").count(), 21);
    assert!(!calls.iter().any(|call| call[1].ends_with(&ids[22])));
    assert!(fixture.scratch_is_empty());
}

#[tokio::test]
async fn scan_includes_the_start_day_and_stops_at_first_strictly_older_day() {
    let ids = (0..10)
        .map(|i| format!("testVid{i:04}"))
        .collect::<Vec<_>>();
    let fixture = Fake::new(json!({
        "list": {"10": list_reply(&ids)},
        "info": {
            (&ids[0]): reply(info_on(&ids[0], "20201203")),
            (&ids[1]): reply(info_on(&ids[1], "20201203")),
            (&ids[2]): reply(info_on(&ids[2], "20201202"))
        }
    }));
    let day = december(3);
    let scanned = scan_with(&fixture.cli, PROFILE, Some(CHANNEL), day..=day)
        .await
        .unwrap();
    assert!(scanned.complete, "{:?}", scanned.issues);
    assert_eq!(scanned.videos.len(), 2);
    assert_eq!(&scanned.videos[0].video_id, &ids[0]);
    assert_eq!(&scanned.videos[1].video_id, &ids[1]);
    assert_eq!(fixture.calls().len(), 4);
}

#[tokio::test]
async fn scan_reuses_bound_archives_at_the_boundary_and_keeps_only_new_candidates() {
    let [archived_in_window, old, not_visited] = ["testVid0001", "testVid0002", "testVid0003"];
    let ids = [VIDEO, archived_in_window, old, not_visited].map(str::to_owned);
    let fixture = Fake::new(json!({
        "list": {"10": list_reply(&ids)},
        "info": {VIDEO: reply(info_on(VIDEO, "20201204"))}
    }));
    let archived = [(archived_in_window, 3), (old, 2)]
        .into_iter()
        .map(|(id, day)| {
            (
                id.to_owned(),
                ArchivedPublication {
                    channel_id: CHANNEL.into(),
                    published: december(day),
                },
            )
        })
        .collect();
    let mut observed = HashMap::new();
    let scan = scan::scan_with(
        &fixture.cli,
        PROFILE,
        ScanContext {
            progress: |_| {},
            expected_channel_id: Some(CHANNEL),
            window: december(3)..=december(4),
            observed: &mut observed,
            archived: &archived,
        },
        async || true,
        &unpaced(),
    )
    .await
    .unwrap();
    assert!(scan.complete && scan.archived_in_window);
    assert_eq!(scan.channel_id.as_deref(), Some(CHANNEL));
    assert_eq!(
        scan.videos
            .iter()
            .map(|v| v.video_id.as_str())
            .collect::<Vec<_>>(),
        [VIDEO]
    );
    assert_eq!(observed.len(), 1);
    assert!(observed.contains_key(VIDEO));
    assert_eq!(fixture.calls().len(), 2);
}

#[tokio::test]
async fn unbound_scan_requires_remote_owner_before_reuse_and_rechecks_mismatched_records() {
    let [cached, wrong_channel] = ["testVid0004", "testVid0005"];
    let ids = [VIDEO, cached, wrong_channel].map(str::to_owned);
    let fixture = Fake::new(json!({
        "list": {"10": list_reply(&ids)},
        "info": {VIDEO: reply(info_on(VIDEO, "20201204")), wrong_channel: reply(info_on(wrong_channel, "20201203"))}
    }));
    let archived = [
        (VIDEO, CHANNEL, 1), // Cannot cut off an unbound channel from this unverified local date.
        (cached, CHANNEL, 4),
        (wrong_channel, OTHER, 1), // Cannot cut off a confirmed channel from another owner's record.
    ]
    .into_iter()
    .map(|(id, channel, day)| {
        (
            id.to_owned(),
            ArchivedPublication {
                channel_id: channel.into(),
                published: december(day),
            },
        )
    })
    .collect();
    let mut observed = HashMap::new();
    let scan = scan::scan_with(
        &fixture.cli,
        PROFILE,
        ScanContext {
            progress: |_| {},
            expected_channel_id: None,
            window: december(3)..=december(4),
            observed: &mut observed,
            archived: &archived,
        },
        async || true,
        &unpaced(),
    )
    .await
    .unwrap();
    assert!(scan.complete && scan.archived_in_window);
    assert_eq!(scan.channel_id.as_deref(), Some(CHANNEL));
    assert_eq!(
        scan.videos
            .iter()
            .map(|v| v.video_id.as_str())
            .collect::<Vec<_>>(),
        [VIDEO, wrong_channel]
    );
    assert!(!observed.contains_key(cached));
    let lookups = fixture
        .calls()
        .into_iter()
        .skip(1)
        .map(|args| args[1].clone())
        .collect::<Vec<_>>();
    assert_eq!(
        lookups,
        [video_url(VIDEO).unwrap(), video_url(wrong_channel).unwrap()]
    );
}

#[tokio::test]
async fn scan_keeps_window_candidates_but_missing_date_or_info_failure_prevents_success() {
    let ids = (0..5).map(|i| format!("testVid{i:04}")).collect::<Vec<_>>();
    let mut missing_date = info_data(&ids[0], None);
    missing_date["upload_date"] = Value::Null;
    let mut replay = info_data(&ids[2], None);
    replay["live_status"] = json!("was_live");
    let fixture = Fake::new(json!({
        "list": {"10": list_reply(&ids)},
        "info": {
            (&ids[0]): reply(missing_date),
            (&ids[1]): {"response": {"ok": false, "error": {"code": "EXECUTION_FAILED", "message": "unavailable"}}, "status": 1},
            (&ids[2]): reply(replay),
            (&ids[3]): reply(info_on(&ids[3], "20201203")),
            (&ids[4]): reply(info_on(&ids[4], "20201201"))
        }
    }));
    let scanned = scan_with(
        &fixture.cli,
        PROFILE,
        Some(CHANNEL),
        december(2)..=december(4),
    )
    .await
    .unwrap();
    assert!(!scanned.complete);
    assert_eq!(scanned.channel_id.as_deref(), Some(CHANNEL));
    assert_eq!(scanned.videos.len(), 1);
    assert_eq!(&scanned.videos[0].video_id, &ids[3]);
    assert_eq!(
        scanned
            .issues
            .iter()
            .map(|issue| issue.reason)
            .collect::<Vec<_>>(),
        [
            YoutubeError::PublicationTimeMissing,
            YoutubeError::RequestFailed
        ]
    );
    assert!(fixture.scratch_is_empty());
}

#[tokio::test]
async fn scan_deduplicates_changed_lists_and_still_rejects_channel_conflicts() {
    let ids = (0..10)
        .map(|i| format!("testVid{i:04}"))
        .collect::<Vec<_>>();
    let mut info = ids
        .iter()
        .map(|id| (id.clone(), reply(info_on(id, "20201203"))))
        .collect::<serde_json::Map<_, _>>();
    let mut reordered = ids.clone();
    reordered.swap(0, 1);
    reordered.insert(0, VIDEO.into());
    info.insert(VIDEO.into(), reply(info_on(VIDEO, "20201204")));
    let fixture = Fake::new(
        json!({"list": {"10": list_reply(&ids), "20": list_reply(&reordered)}, "info": info}),
    );
    let changed = scan_with(
        &fixture.cli,
        PROFILE,
        Some(CHANNEL),
        december(2)..=december(4),
    )
    .await
    .unwrap();
    assert!(changed.complete);
    assert_eq!(changed.videos.len(), 11);
    assert_eq!(changed.videos.last().unwrap().video_id, VIDEO);
    assert!(changed.issues.is_empty());
    assert_eq!(
        fixture
            .calls()
            .iter()
            .filter(|call| call[0] == "info")
            .count(),
        11
    );

    info.get_mut(&ids[1]).unwrap()["response"]["data"]["channel_id"] = json!(OTHER);
    let fixture = Fake::new(json!({"list": {"10": list_reply(&ids[..2])}, "info": info}));
    let conflict = scan_with(&fixture.cli, PROFILE, None, december(2)..=december(4))
        .await
        .unwrap();
    assert!(!conflict.complete);
    assert_eq!(conflict.channel_id, None);
    assert!(conflict.videos.is_empty());
    assert_eq!(conflict.issues[0].reason, YoutubeError::IdentityMismatch);
}

#[tokio::test]
async fn scan_completes_confirmed_empty_videos_tab_without_inventing_channel_id() {
    for expected_id in [None, Some(CHANNEL)] {
        let fixture = Fake::new(json!({"list": {"10": list_reply(&[])}}));
        let scan = scan_with(
            &fixture.cli,
            PROFILE,
            expected_id,
            december(1)..=december(2),
        )
        .await
        .unwrap();
        assert!(scan.complete);
        assert_eq!(scan.channel_id.as_deref(), expected_id);
        assert!(scan.issues.is_empty());
        assert!(scan.videos.is_empty());
        assert_eq!(fixture.calls().len(), 1);
    }
}

#[tokio::test]
async fn scan_rejects_failed_or_malformed_empty_list() {
    let mut wrong_count = list_reply(&[]);
    wrong_count["response"]["data"]["count"] = json!(9);
    let mut wrong_url = list_reply(&[]);
    wrong_url["response"]["data"]["url"] = json!(format!("{PROFILE}/shorts"));
    let failed = json!({
        "response": {"ok": false, "error": {"code": "EXECUTION_FAILED"}},
        "status": 1
    });
    for (response, error) in [
        (wrong_count, YoutubeError::InvalidResponse),
        (wrong_url, YoutubeError::InvalidResponse),
        (failed, YoutubeError::RequestFailed),
    ] {
        let fixture = Fake::new(json!({"list": {"10": response}}));
        assert_eq!(
            scan_with(&fixture.cli, PROFILE, None, december(1)..=december(2),).await,
            Err(error)
        );
    }
}

#[tokio::test]
async fn po_token_session_starts_reuses_and_stops_on_last_drop() {
    use super::po_token::{PoTokenManager, PoTokenSession, YtdPolicy};
    use std::sync::Arc;
    use std::time::Duration;

    let root = tempfile::tempdir().unwrap();
    let executable = root.path().join("ytd");
    let state_dir = root.path().join("state");
    fs::create_dir(&state_dir).unwrap();
    let script = format!(
        r#"#!/usr/bin/python3
import json, os, pathlib, signal, sys, time

state = pathlib.Path({state:?})
args = sys.argv[1:]
if args[:2] == ['po-token', 'serve']:
    ready = pathlib.Path(args[args.index('--ready-file') + 1])
    with (state / 'starts.log').open('a') as f:
        f.write(str(os.getpid()) + '\n')
    stopped = False
    def on_term(*_):
        global stopped
        stopped = True
    signal.signal(signal.SIGTERM, on_term)
    ready.write_text(json.dumps({{'url': 'http://127.0.0.1:45999', 'port': 45999}}))
    while not stopped:
        time.sleep(0.02)
    (state / 'stopped.flag').write_text('yes')
    print(json.dumps({{'ok': True, 'data': {{'stopped': True}}}}))
    sys.exit(0)
if args[0] == 'info':
    with (state / 'env.jsonl').open('a') as f:
        f.write(json.dumps({{
            'enabled': os.environ.get('PO_TOKEN_ENABLED'),
            'url': os.environ.get('PO_TOKEN_PROVIDER_URL'),
        }}) + '\n')
    print(json.dumps({{'ok': True, 'data': {{
        'id': '{VIDEO}',
        'channel_id': '{CHANNEL}',
        'channel': '测试频道',
        'title': '测试标题',
        'webpage_url': 'https://www.youtube.com/watch?v={VIDEO}',
        'upload_date': '20261202',
        'live_status': 'not_live',
    }}}}))
    sys.exit(0)
sys.exit(2)
"#,
        state = state_dir.to_str().unwrap(),
    );
    fs::write(&executable, script).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();

    let temp_root = root.path().join("tmp");
    fs::create_dir(&temp_root).unwrap();
    let manager = Arc::new(PoTokenManager::default());

    // Disabled policy explicitly sets PO_TOKEN_ENABLED=false and clears URL.
    let disabled_cli = Cli {
        executable: executable.clone(),
        temp_root: temp_root.clone(),
        invocations: Default::default(),
        policy: YtdPolicy::default(),
    };
    query_info(&disabled_cli, VIDEO).await.unwrap();

    // Two concurrent leases share a single po-token serve instance.
    let s1 = PoTokenSession::acquire_with(
        manager.clone(),
        &executable,
        &temp_root,
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert_eq!(
        s1.policy(),
        &YtdPolicy {
            provider_url: Some("http://127.0.0.1:45999".into()),
            cookies: None
        }
    );
    let s2 = PoTokenSession::acquire_with(
        manager.clone(),
        &executable,
        &temp_root,
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert_eq!(s2.policy(), s1.policy());

    let enabled_cli = Cli {
        executable: executable.clone(),
        temp_root: temp_root.clone(),
        invocations: Default::default(),
        policy: s1.policy().clone(),
    };
    query_info(&enabled_cli, VIDEO).await.unwrap();

    drop(s1);
    assert!(!state_dir.join("stopped.flag").exists());
    drop(s2);
    assert!(state_dir.join("stopped.flag").exists());

    let starts: Vec<_> = fs::read_to_string(state_dir.join("starts.log"))
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(starts.len(), 1);

    let envs: Vec<Value> = fs::read_to_string(state_dir.join("env.jsonl"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        envs,
        vec![
            json!({"enabled": "false", "url": null}),
            json!({"enabled": "true", "url": "http://127.0.0.1:45999"}),
        ]
    );
}

#[tokio::test]
async fn po_token_session_reports_cli_error_when_startup_fails() {
    use super::po_token::{PoTokenManager, PoTokenSession};
    use std::sync::Arc;
    use std::time::Duration;

    let root = tempfile::tempdir().unwrap();
    let executable = root.path().join("ytd");
    fs::write(
        &executable,
        "#!/usr/bin/python3\nimport json, sys\nprint(json.dumps({'ok': False, 'error': {'code': 'MISSING_DEPENDENCY', 'message': '缺少 Node.js 22+'}}))\nsys.exit(3)\n",
    )
    .unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();

    let temp_root = root.path().join("tmp");
    fs::create_dir(&temp_root).unwrap();
    let err = PoTokenSession::acquire_with(
        Arc::new(PoTokenManager::default()),
        &executable,
        &temp_root,
        Duration::from_secs(5),
    )
    .await
    .err()
    .unwrap();
    assert!(err.contains("PO Token 验证服务启动失败"), "{err}");
    assert!(err.contains("缺少 Node.js 22+"), "{err}");
}
