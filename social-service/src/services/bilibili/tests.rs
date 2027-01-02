#![cfg(unix)]
use super::*;
use crate::{
    models::{
        bilibili::{AttemptStatus, ListQuery, TaskStatus, Window},
        collection::ManualResult,
    },
    platforms::bilibili as platform,
    services::{account, browser, schedule},
};
use serde_json::{json, Value};
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, process::Command};
const FIRST: &str = "BV0000000001";
const MULTI: &str = "BV0000000002";
const FIXTURE: &str = r#"#!/usr/bin/python3
import json, os, pathlib, sys, urllib.parse
from datetime import date,timedelta
root=pathlib.Path(__file__).parent
mode=(root/'mode').read_text()
stage=(root/'stage').read_text() if (root/'stage').exists() else ''
day=date.fromisoformat((root/'day').read_text())
a=sys.argv[1:]; action,url=a[:2]
assert a[-1]=='--json'
assert os.environ.get('PO_TOKEN_ENABLED')=='false'
assert 'PO_TOKEN_PROVIDER_URL' not in os.environ
log=root/'calls'
previous=[json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []
with log.open('a') as out: out.write(json.dumps([action,url,a[2:]])+'\n')
if '--cookies' in a: assert pathlib.Path(a[a.index('--cookies')+1]).name=='bilibili.cookies'
def fail(message='query failed',detail='metadata_timeout'):
 print(json.dumps({'ok':False,'error':{'code':'EXECUTION_FAILED','message':message,'detail':detail}}));sys.exit(1)
uid='123';first='BV0000000001';multi='BV0000000002'
parsed=urllib.parse.urlparse(url);part=int(urllib.parse.parse_qs(parsed.query).get('p',['1'])[0]);bv=parsed.path.rstrip('/').split('/')[-1]
if bv.startswith('av') or parsed.hostname=='b23.tv': bv=first
if action=='channel':
 data={'channelId':uid,'channelName':'更新昵称' if stage else '合成UP主','avatarUrl':None}
elif action=='list':
 limit=int(a[a.index('--limit')+1])
 if mode=='list-fail' or mode=='list-fail-once' and not any(p[0]=='list' for p in previous): fail()
 if mode=='restricted' and not any(p[0]=='list' for p in previous): fail('HTTP Error 412: 访问频繁或请求被平台拦截',None)
 if mode=='empty': ids=[]
 elif mode=='grow': ids=['BV'+str(n).zfill(10) for n in range(1,min(limit,12)+1)]
 else: ids=[first,multi]
 data={'url':url,'count':len(ids),'entries':[{'id':v,'url':'https://www.bilibili.com/video/'+v} for v in ids]}
elif action=='info':
 if mode=='info-fail': fail()
 if mode.startswith('info-error-'): fail(detail=mode.removeprefix('info-error-'))
 if mode.startswith('mixed-error-') and bv==multi: fail(detail=mode.removeprefix('mixed-error-'))
 published=day-timedelta(days=95) if mode=='grow' and bv.endswith('0012') else day
 n=3 if bv==multi else 1
 if mode=='missing-date': published=None
 data={'id':bv+'_p'+str(part),'uploader_id':uid,'uploader':'合成UP主','title':'合成标题 '+bv,'webpage_url':'https://www.bilibili.com/video/'+bv+'?p='+str(part),'upload_date':published.strftime('%Y%m%d') if published else None,'duration':123,'view_count':10,'like_count':0,'comment_count':None,'part_count':n,'parts':[{'part':p,'title':'分集'+str(p),'duration':100+p,'url':'https://www.bilibili.com/video/'+bv+'?p='+str(p)} for p in range(1,n+1)]}
 if mode=='unsupported-info': data['live_status']='is_live'
elif action=='download':
 assert a[2:4]==['--transcript-only','-o']; assert a[4]==os.environ['TMPDIR']
 assert '--gpu' in a or '--cpu' in a
 if mode.startswith('download-error-'): fail(detail=mode.removeprefix('download-error-'))
 if mode=='gpu-fail': fail("GPU unavailable", "transcription_failed")
 if mode=='download-fail' or mode=='download-fail-once' and not any(p[0]=='download' and p[1]==url for p in previous): fail()
 data={'videoId':bv if part==1 else bv+'_p'+str(part),'channelId':uid,'channelName':'合成UP主','title':'合成标题','url':'https://www.bilibili.com/video/'+bv+'?p='+str(part),'observedMs':int(__import__('time').time()*1000),'publishedDate':day.isoformat(),'durationSeconds':123,'source':'subtitle','text':'[00:01] 合成原文\n不翻译不改写','language':'zh','segments':[{'startMs':1000,'endMs':2000,'text':'合成原文','append':False,'offsets':[]}]}
else: raise AssertionError(action)
print(json.dumps({'ok':True,'data':data}))
"#;

fn fixture(name: &str, mode: &str) -> ImportResult<Option<PathBuf>> {
    if let Some(root) = std::env::var_os("SOCIAL_BILIBILI_FIXTURE") {
        return Ok(Some(root.into()));
    }
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::write(root.join("ytd"), FIXTURE)?;
    fs::set_permissions(root.join("ytd"), fs::Permissions::from_mode(0o700))?;
    fs::write(root.join("mode"), mode)?;
    fs::write(
        root.join("day"),
        chrono::Local::now().date_naive().to_string(),
    )?;
    let output = Command::new(std::env::current_exe()?)
        .args(["--exact", name.split_once("::").unwrap().1, "--nocapture"])
        .env("PATH", root)
        .env("TZ", "UTC")
        .env("SOCIAL_BILIBILI_FIXTURE", root)
        .env("PO_TOKEN_ENABLED", "true")
        .env("PO_TOKEN_PROVIDER_URL", "http://should-not-be-used.invalid")
        .output()?;
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
    Ok(None)
}
fn calls(root: &Path) -> ImportResult<Vec<Value>> {
    Ok(fs::read_to_string(root.join("calls"))?
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?)
}
fn task_id(result: ManualResult) -> i64 {
    match result {
        ManualResult::Bilibili { task_id, .. } => task_id,
        _ => panic!("wrong platform"),
    }
}
async fn followed(data: &Path, enabled: bool) -> ImportResult<i64> {
    let id = account::follow_with_platforms(
        data,
        "https://space.bilibili.com/123/video?from=test",
        "",
        "note",
        None,
        Some(enabled),
    )
    .await?;
    // Replay fixed scheduled points after this synthetic account was enabled.
    if enabled {
        crate::db::open(data)?.execute(
            "UPDATE followed_accounts SET bilibili_enabled_ms=0 WHERE id=?1",
            [id],
        )?;
    }
    Ok(id)
}
fn scheduled(data: &Path, at: i64, slot: i64) -> ImportResult<tasks::Prepared> {
    tasks::prepare_scheduled(data, tasks::try_lease(data)?.unwrap(), at, slot)?
        .ok_or_else(|| "no scheduled task".into())
}
fn at_day(day: chrono::NaiveDate) -> i64 {
    day.and_hms_opt(12, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp_millis()
}

#[tokio::test]
async fn mixed_uncollectable_entries_do_not_fail_scheduled_sync_or_block_checkpoint(
) -> ImportResult<()> {
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::mixed_uncollectable_entries_do_not_fail_scheduled_sync_or_block_checkpoint"
        ),
        "normal",
    )?
    else {
        return Ok(());
    };
    let today = chrono::Local::now().date_naive();
    let now = at_day(today);
    for detail in [
        "video_unavailable",
        "private_or_members_only",
        "unsupported_video",
    ] {
        let data = root.join(detail);
        let account = followed(&data, true).await?;
        fs::write(root.join("mode"), format!("mixed-error-{detail}"))?;
        for offset in [0, 86_400_000] {
            let prepared = scheduled(&data, now + offset, now + offset - 1)?;
            let id = task_id(run(&data, Job::Scheduled(prepared), || {}).await?);
            let result = details(&data, id)?;
            assert_eq!(
                result.task.status,
                TaskStatus::Success,
                "{detail}: {result:?}"
            );
            let channel = &result.attempts[0].result;
            assert_eq!(channel.status, AttemptStatus::Success);
            assert!(channel.complete_scan);
            assert!(channel.failures.is_empty());
            assert!(channel.reason.is_none());
            assert_eq!(
                Bilibili::open(&data)?
                    .channel_sync(account)?
                    .unwrap()
                    .through_date,
                Some(today + chrono::Days::new((offset / 86_400_000) as u64))
            );
        }
        assert!(Bilibili::open(&data)?.contains(FIRST)?);
        assert!(!Bilibili::open(&data)?.contains(MULTI)?);
    }
    Ok(())
}

#[tokio::test]
async fn transcript_exclusions_do_not_fail_channel_sync_or_block_checkpoint() -> ImportResult<()> {
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::transcript_exclusions_do_not_fail_channel_sync_or_block_checkpoint"
        ),
        "normal",
    )?
    else {
        return Ok(());
    };
    let today = chrono::Local::now().date_naive();
    let now = at_day(today);
    for detail in [
        "unsupported_video",
        "not_published",
        "private_or_members_only",
        "video_unavailable",
    ] {
        let data = root.join(detail);
        let account = followed(&data, true).await?;
        fs::write(root.join("mode"), format!("download-error-{detail}"))?;
        let prepared = scheduled(&data, now, now - 1)?;
        let id = task_id(run(&data, Job::Scheduled(prepared), || {}).await?);
        let result = details(&data, id)?;
        assert_eq!(
            result.task.status,
            TaskStatus::Success,
            "{detail}: {result:?}"
        );
        assert_eq!((result.task.added, result.task.placeholders_added), (0, 1));
        assert_eq!(result.attempts.len(), 1);
        assert!(result.attempts[0].result.complete_scan);
        assert!(result.attempts[0].result.failures.is_empty());
        assert!(result.attempts[0].result.reason.is_none());
        assert!(!Bilibili::open(&data)?.contains(FIRST)?);
        assert_eq!(
            Bilibili::open(&data)?
                .channel_sync(account)?
                .unwrap()
                .through_date,
            Some(today)
        );
    }
    Ok(())
}

#[tokio::test]
async fn manual_links_report_private_and_unavailable_errors_and_keep_unsupported_skipped(
) -> ImportResult<()> {
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::manual_links_report_private_and_unavailable_errors_and_keep_unsupported_skipped"
        ),
        "normal",
    )?
    else {
        return Ok(());
    };
    for stage in ["info", "download"] {
        for (detail, expected) in [
            (
                "private_or_members_only",
                platform::BilibiliError::PrivateOrMembersOnly,
            ),
            (
                "video_unavailable",
                platform::BilibiliError::VideoUnavailable,
            ),
        ] {
            let mode = format!("{stage}-error-{detail}");
            let data = root.join(&mode);
            fs::write(root.join("mode"), &mode)?;
            let url = platform::video_url(FIRST)?;
            let id = task_id(run(&data, Job::Link(url.clone()), || {}).await?);
            let result = details(&data, id)?;
            assert_eq!(result.task.status, TaskStatus::Failed);
            assert_eq!(
                result.task.error.as_deref(),
                Some(expected.to_string().as_str())
            );
            assert_eq!(result.attempts[0].result.status, AttemptStatus::Failed);
            let store = Bilibili::open(&data)?;
            let (direct_id, _) = store.start_task(
                &crate::models::bilibili::NewTask {
                    kind: crate::models::bilibili::TaskKind::Link,
                    trigger: crate::models::bilibili::TaskTrigger::Manual,
                    source_task_id: None,
                    planned_ms: None,
                    started_ms: now_ms(),
                },
                &[result.attempts[0].target.clone()],
            )?;
            store.begin_attempt(direct_id, 1)?;
            let error = execute::collect_link(
                &data,
                &url,
                (direct_id, 1),
                &platform::YtdPolicy::default(),
                false,
            )
            .await
            .err()
            .expect("manual link must return an error, not an exclusion");
            assert_eq!(
                error.downcast_ref::<platform::BilibiliError>(),
                Some(&expected)
            );
            assert!(!Bilibili::open(&data)?.contains(FIRST)?);
        }
    }
    fs::write(root.join("mode"), "unsupported-info")?;
    let data = root.join("unsupported");
    let id = task_id(run(&data, Job::Link(platform::video_url(FIRST)?), || {}).await?);
    let result = details(&data, id)?;
    assert_eq!(result.task.status, TaskStatus::Skipped);
    assert_eq!(result.attempts[0].result.status, AttemptStatus::Skipped);
    Ok(())
}

#[tokio::test]
async fn uncollectable_metric_reviews_are_skipped_without_failing_round_or_changing_history(
) -> ImportResult<()> {
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::uncollectable_metric_reviews_are_skipped_without_failing_round_or_changing_history"
        ),
        "normal",
    )?
    else {
        return Ok(());
    };
    let data = root.join("data");
    followed(&data, true).await?;
    let today = chrono::Local::now().date_naive();
    let now = at_day(today);
    let initial = scheduled(&data, now, now - 1)?;
    run(&data, Job::Scheduled(initial), || {}).await?;
    let before = metric_history(&data, FIRST)?;
    for (index, (detail, expected)) in [
        (
            "private_or_members_only",
            platform::BilibiliError::PrivateOrMembersOnly,
        ),
        (
            "video_unavailable",
            platform::BilibiliError::VideoUnavailable,
        ),
        (
            "unsupported_video",
            platform::BilibiliError::UnsupportedVideo,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        fs::write(root.join("mode"), format!("info-error-{detail}"))?;
        let offset = index as i64 + 1;
        let prepared = scheduled(&data, now + offset, now + offset - 1)?;
        let id = task_id(run(&data, Job::Scheduled(prepared), || {}).await?);
        let result = details(&data, id)?;
        assert_eq!(
            result.task.status,
            TaskStatus::Success,
            "{detail}: {result:?}"
        );
        let reviews = result
            .attempts
            .iter()
            .filter(|attempt| {
                attempt.target.stage == crate::models::bilibili::AttemptStage::Metrics
            })
            .collect::<Vec<_>>();
        assert!(!reviews.is_empty());
        for review in reviews {
            assert_eq!(review.result.status, AttemptStatus::Skipped);
            assert_eq!(
                review.result.reason.as_deref(),
                Some(expected.to_string().as_str())
            );
            assert!(review.result.failures.is_empty());
        }
        assert_eq!(metric_history(&data, FIRST)?, before);
    }
    assert_eq!(
        calls(&root)?
            .iter()
            .filter(|call| call[0] == "download")
            .count(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn single_link_preserves_original_deduplicates_and_metrics_failure_keeps_history(
) -> ImportResult<()> {
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::single_link_preserves_original_deduplicates_and_metrics_failure_keeps_history"
        ),
        "normal",
    )?
    else {
        return Ok(());
    };
    let data = root.join("data");
    let url = platform::video_url(FIRST)?;
    let id = task_id(run(&data, Job::Link(url.clone()), || {}).await?);
    assert_eq!(details(&data, id)?.task.status, TaskStatus::Success);
    let item = detail(&data, FIRST)?;
    assert_eq!(item.transcript.text, "[00:01] 合成原文\n不翻译不改写");
    assert_eq!(item.transcript.segments[0].start_ms, Some(1000));
    assert_eq!(item.part.summary.metrics.likes.as_ref().unwrap().count, 0);
    assert!(item.part.summary.metrics.comments.is_none());
    set_favorite(&data, FIRST, true)?;
    run(&data, Job::Link(url), || {}).await?;
    assert_eq!(
        calls(&root)?.iter().filter(|c| c[0] == "download").count(),
        1
    );
    assert_eq!(favorite_count(&data)?, 1);
    let before = metric_history(&data, FIRST)?;
    fs::write(root.join("mode"), "info-fail")?;
    assert!(sync_metrics(&data, FIRST, || {}).await.is_err());
    assert_eq!(metric_history(&data, FIRST)?, before);
    assert_eq!(
        history(&data)?[0].kind,
        crate::models::bilibili::TaskKind::Metrics
    );
    assert!(account::list(&data)?.is_empty());
    Ok(())
}

#[tokio::test]
async fn multi_link_creates_only_placeholders_then_part_collection_preserves_favorite_and_other_parts(
) -> ImportResult<()> {
    let Some(root)=fixture(concat!(module_path!(),"::multi_link_creates_only_placeholders_then_part_collection_preserves_favorite_and_other_parts"),"normal")? else {return Ok(())};
    let data = root.join("data");
    let task = task_id(run(&data, Job::Link(platform::video_url(MULTI)?), || {}).await?);
    assert_eq!(details(&data, task)?.task.placeholders_added, 1);
    assert_eq!(details(&data, task)?.task.status, TaskStatus::Success);
    assert_eq!(video_detail(&data, MULTI)?.parts.len(), 3);
    assert!(list(&data, &ListQuery::default())?.is_empty());
    assert!(detail(&data, MULTI).is_err());
    assert_eq!(
        calls(&root)?.iter().filter(|c| c[0] == "download").count(),
        0
    );
    set_favorite(&data, MULTI, true)?;
    run(
        &data,
        Job::Part {
            bvid: MULTI.into(),
            part: 3,
        },
        || {},
    )
    .await?;
    run(
        &data,
        Job::Part {
            bvid: MULTI.into(),
            part: 3,
        },
        || {},
    )
    .await?;
    let saved = video_detail(&data, MULTI)?;
    assert_eq!(saved.summary.collected_parts, 1);
    assert!(saved.parts[0].transcript.is_none());
    assert_eq!(
        list(&data, &ListQuery::default())?[0].video_id,
        format!("{MULTI}_p3")
    );
    assert!(saved.summary.favorite);
    run(&data, Job::Link(platform::part_url(MULTI, 2)?), || {}).await?;
    assert_eq!(list(&data, &ListQuery::default())?.len(), 2);
    assert_eq!(
        calls(&root)?.iter().filter(|c| c[0] == "download").count(),
        2
    );
    assert!(run(
        &data,
        Job::Part {
            bvid: MULTI.into(),
            part: 4
        },
        || {}
    )
    .await
    .is_err());
    assert!(account::list(&data)?.is_empty());
    Ok(())
}

#[tokio::test]
async fn pasted_part_without_existing_card_builds_directory_and_collects_only_requested_part(
) -> ImportResult<()> {
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::pasted_part_without_existing_card_builds_directory_and_collects_only_requested_part"
        ),
        "normal",
    )?
    else {
        return Ok(());
    };
    let data = root.join("data");
    assert!(run(
        &data,
        Job::Part {
            bvid: MULTI.into(),
            part: 2
        },
        || {}
    )
    .await
    .is_err());
    let id = task_id(run(&data, Job::Link(platform::part_url(MULTI, 2)?), || {}).await?);
    assert_eq!(
        details(&data, id)?.task.kind,
        crate::models::bilibili::TaskKind::Part
    );
    let saved = video_detail(&data, MULTI)?;
    assert_eq!(saved.parts.len(), 3);
    assert_eq!(saved.summary.collected_parts, 1);
    assert!(saved.parts[0].collected_ms.is_none());
    assert!(saved.parts[2].collected_ms.is_none());
    assert_eq!(
        detail(&data, &format!("{MULTI}_p2"))?
            .transcript
            .language
            .as_deref(),
        Some("zh")
    );
    let downloads: Vec<_> = calls(&root)?
        .into_iter()
        .filter(|c| c[0] == "download")
        .collect();
    assert_eq!(downloads.len(), 1);
    assert_eq!(downloads[0][1], platform::part_url(MULTI, 2)?);
    assert!(downloads[0][2]
        .as_array()
        .unwrap()
        .contains(&json!("--cpu")));
    Ok(())
}

#[tokio::test]
async fn collection_router_and_notifications_keep_bilibili_separate_and_refuse_collections(
) -> ImportResult<()> {
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::collection_router_and_notifications_keep_bilibili_separate_and_refuse_collections"
        ),
        "normal",
    )?
    else {
        return Ok(());
    };
    let data = root.join("data");
    let batch = crate::services::archive::Batch::default();
    let (tx, rx) = std::sync::mpsc::channel();
    batch.watch(move |e| tx.send(e).unwrap());
    let collect = |request| crate::services::collection::Job::Manual(request, Default::default());
    let result = crate::services::collection::run(
        &data,
        None,
        &batch,
        collect(crate::models::collection::Request::Link(
            platform::video_url(MULTI)?,
        )),
        |_| true,
    )
    .await?
    .unwrap();
    assert!(matches!(result, ManualResult::Bilibili { .. }));
    crate::services::collection::run(
        &data,
        None,
        &batch,
        collect(crate::models::collection::Request::BilibiliPart {
            bvid: MULTI.into(),
            part: 2,
        }),
        |_| true,
    )
    .await?;
    let before = calls(&root)?.len();
    assert!(crate::services::collection::run(
        &data,
        None,
        &batch,
        collect(crate::models::collection::Request::Link(
            "https://space.bilibili.com/123/lists/456".into()
        )),
        |_| true
    )
    .await
    .is_err());
    assert_eq!(calls(&root)?.len(), before);
    let events: Vec<_> = rx.try_iter().collect();
    assert!(!events.is_empty());
    assert!(events
        .iter()
        .all(|e| matches!(e, crate::models::batch::Event::BilibiliChanged { .. })));
    Ok(())
}

#[tokio::test]
async fn manual_history_repair_keeps_its_original_day_range_and_never_creates_progress(
) -> ImportResult<()> {
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::manual_history_repair_keeps_its_original_day_range_and_never_creates_progress"
        ),
        "list-fail",
    )?
    else {
        return Ok(());
    };
    let data = root.join("data");
    let account = followed(&data, false).await?;
    let original = task_id(
        run(
            &data,
            Job::Channels {
                account_ids: None,
                days: 2,
            },
            || {},
        )
        .await?,
    );
    let window = details(&data, original)?.attempts[0].target.window;
    fs::write(root.join("mode"), "normal")?;
    let repaired = task_id(run(&data, Job::Retry(original), || {}).await?);
    assert_eq!(details(&data, repaired)?.attempts[0].target.window, window);
    assert!(Bilibili::open(&data)?.channel_sync(account)?.is_none());
    assert!(details(&data, original)?.task.resolved);
    assert_eq!(details(&data, original)?.task.status, TaskStatus::Failed);
    Ok(())
}

#[tokio::test]
async fn manual_scan_includes_paused_up_without_advancing_scheduled_progress() -> ImportResult<()> {
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::manual_scan_includes_paused_up_without_advancing_scheduled_progress"
        ),
        "normal",
    )?
    else {
        return Ok(());
    };
    let data = root.join("data");
    let account = followed(&data, false).await?;
    let task = task_id(
        run(
            &data,
            Job::Channels {
                account_ids: Some(vec![account]),
                days: 1,
            },
            || {},
        )
        .await?,
    );
    let result = details(&data, task)?;
    assert_eq!(result.task.status, TaskStatus::Success);
    assert_eq!((result.task.added, result.task.placeholders_added), (1, 1));
    assert!(Bilibili::open(&data)?.channel_sync(account)?.is_none());
    assert!(run(
        &data,
        Job::Channels {
            account_ids: None,
            days: 0
        },
        || {}
    )
    .await
    .is_err());
    assert!(account::accounts(&data)?.is_empty());
    assert!(account::youtube_channels(&data, None).is_err());
    Ok(())
}

#[tokio::test]
async fn scheduled_ninety_days_incremental_dedup_and_multi_placeholders_advance_progress(
) -> ImportResult<()> {
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::scheduled_ninety_days_incremental_dedup_and_multi_placeholders_advance_progress"
        ),
        "normal",
    )?
    else {
        return Ok(());
    };
    let data = root.join("data");
    let account = followed(&data, true).await?;
    let today = chrono::Local::now().date_naive();
    let now = at_day(today);
    let prepared = scheduled(&data, now, now - 1)?;
    let attempt = details(&data, prepared.id)?.attempts.remove(0);
    assert_eq!(
        attempt.target.window,
        Some(Window {
            from_date: today - chrono::Days::new(89),
            to_date: today
        })
    );
    run(&data, Job::Scheduled(prepared), || {}).await?;
    assert_eq!(
        Bilibili::open(&data)?
            .channel_sync(account)?
            .unwrap()
            .through_date,
        Some(today)
    );
    let prepared = scheduled(&data, now + 1, now)?;
    assert_eq!(
        details(&data, prepared.id)?.attempts[0]
            .target
            .window
            .unwrap()
            .from_date,
        today
    );
    run(&data, Job::Scheduled(prepared), || {}).await?;
    assert_eq!(
        calls(&root)?.iter().filter(|c| c[0] == "download").count(),
        1
    );
    assert_eq!(list_cards(&data, &ListQuery::default())?.len(), 2);
    Ok(())
}

#[tokio::test]
async fn empty_space_succeeds_and_only_scheduled_scan_advances() -> ImportResult<()> {
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::empty_space_succeeds_and_only_scheduled_scan_advances"
        ),
        "empty",
    )?
    else {
        return Ok(());
    };
    let data = root.join("data");
    let account = followed(&data, true).await?;
    let today = chrono::Local::now().date_naive();
    let now = at_day(today);
    let task = task_id(
        run(
            &data,
            Job::Channels {
                account_ids: None,
                days: 1,
            },
            || {},
        )
        .await?,
    );
    assert_eq!(details(&data, task)?.task.status, TaskStatus::Success);
    assert!(Bilibili::open(&data)?.channel_sync(account)?.is_none());
    let job = scheduled(&data, now, now - 1)?;
    run(&data, Job::Scheduled(job), || {}).await?;
    assert_eq!(
        Bilibili::open(&data)?
            .channel_sync(account)?
            .unwrap()
            .through_date,
        Some(today)
    );
    Ok(())
}

#[tokio::test]
async fn retry_queue_and_history_repair_preserve_original_failure_and_initial_anchor(
) -> ImportResult<()> {
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::retry_queue_and_history_repair_preserve_original_failure_and_initial_anchor"
        ),
        "list-fail",
    )?
    else {
        return Ok(());
    };
    let data = root.join("data");
    let account = followed(&data, true).await?;
    let today = chrono::Local::now().date_naive();
    let now = at_day(today);
    let task = scheduled(&data, now, now - 1)?;
    let id = task_id(run(&data, Job::Scheduled(task), || {}).await?);
    assert_eq!(details(&data, id)?.attempts.len(), 2);
    assert!(details(&data, id)?.attempts[1].target.automatic_retry);
    let sync = Bilibili::open(&data)?.channel_sync(account)?.unwrap();
    assert_eq!(sync.initial_from_date, today - chrono::Days::new(89));
    assert!(sync.through_date.is_none());
    fs::write(root.join("mode"), "normal")?;
    let repaired = task_id(run(&data, Job::Retry(id), || {}).await?);
    assert_eq!(details(&data, repaired)?.task.source_task_id, Some(id));
    let original = details(&data, id)?;
    assert_eq!(original.task.status, TaskStatus::Failed);
    assert!(original.task.resolved);
    assert!(original
        .attempts
        .iter()
        .all(|a| a.result.status == AttemptStatus::Failed));
    assert_eq!(
        Bilibili::open(&data)?
            .channel_sync(account)?
            .unwrap()
            .through_date,
        Some(today)
    );
    Ok(())
}

#[tokio::test]
async fn transient_channel_failure_is_automatically_retried_once_at_tail() -> ImportResult<()> {
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::transient_channel_failure_is_automatically_retried_once_at_tail"
        ),
        "list-fail-once",
    )?
    else {
        return Ok(());
    };
    let data = root.join("data");
    followed(&data, false).await?;
    let id = task_id(
        run(
            &data,
            Job::Channels {
                account_ids: None,
                days: 1,
            },
            || {},
        )
        .await?,
    );
    let task = details(&data, id)?;
    assert_eq!(task.task.status, TaskStatus::Success);
    assert_eq!(task.attempts.len(), 2);
    assert_eq!(task.attempts[0].result.status, AttemptStatus::Failed);
    assert_eq!(task.attempts[1].result.status, AttemptStatus::Success);
    Ok(())
}

#[tokio::test]
async fn missing_publication_never_proves_window_covered() -> ImportResult<()> {
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::missing_publication_never_proves_window_covered"
        ),
        "missing-date",
    )?
    else {
        return Ok(());
    };
    let data = root.join("data");
    let account = followed(&data, true).await?;
    let now = chrono::Utc::now().timestamp_millis();
    let job = scheduled(&data, now, now - 1)?;
    let id = task_id(run(&data, Job::Scheduled(job), || {}).await?);
    assert_eq!(details(&data, id)?.task.status, TaskStatus::Failed);
    assert!(Bilibili::open(&data)?
        .channel_sync(account)?
        .unwrap()
        .through_date
        .is_none());
    assert!(!calls(&root)?.iter().any(|c| c[0] == "download"));
    Ok(())
}

#[tokio::test]
async fn list_limit_doubles_until_strictly_before_start_day() -> ImportResult<()> {
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::list_limit_doubles_until_strictly_before_start_day"
        ),
        "grow",
    )?
    else {
        return Ok(());
    };
    let data = root.join("data");
    followed(&data, false).await?;
    let id = task_id(
        run(
            &data,
            Job::Channels {
                account_ids: None,
                days: 1,
            },
            || {},
        )
        .await?,
    );
    assert_eq!(details(&data, id)?.task.status, TaskStatus::Success);
    let limits: Vec<_> = calls(&root)?
        .into_iter()
        .filter(|c| c[0] == "list")
        .map(|c| c[2][1].clone())
        .collect();
    assert_eq!(limits, vec![json!("10"), json!("20")]);
    assert!(!Bilibili::open(&data)?.contains("BV0000000012")?);
    Ok(())
}

#[tokio::test]
async fn preview_follow_refresh_keep_custom_nickname_notes_and_schedule_state() -> ImportResult<()>
{
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::preview_follow_refresh_keep_custom_nickname_notes_and_schedule_state"
        ),
        "normal",
    )?
    else {
        return Ok(());
    };
    let data = root.join("data");
    assert_eq!(
        account::preview_bilibili_profile(&data, "https://space.bilibili.com/123")
            .await?
            .name,
        "合成UP主"
    );
    assert!(account::list(&data)?.is_empty());
    let id = followed(&data, false).await?;
    assert!(!account::list(&data)?[0].enabled);
    account::edit(&data, id, "我的昵称", "私有备注")?;
    fs::write(root.join("stage"), "renamed")?;
    account::refresh_bilibili_profile(&data, id).await?;
    let followed = &account::list(&data)?[0];
    assert_eq!(
        (&followed.name, &followed.notes, followed.enabled),
        (&"我的昵称".to_owned(), &"私有备注".to_owned(), false)
    );
    assert_eq!(
        Bilibili::open(&data)?.profile("123")?.unwrap().name,
        "更新昵称"
    );
    assert!(account::bilibili_avatars(&data)?.is_empty());
    Ok(())
}

#[tokio::test]
async fn all_calls_use_only_bilibili_cookies_disable_po_token_and_honor_gpu() -> ImportResult<()> {
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::all_calls_use_only_bilibili_cookies_disable_po_token_and_honor_gpu"
        ),
        "normal",
    )?
    else {
        return Ok(());
    };
    let data = root.join("data");
    let bili = root.join("bilibili.cookies");
    let yt = root.join("youtube.cookies");
    fs::write(&bili, "bili")?;
    fs::write(&yt, "youtube")?;
    let (settings, mut config) = browser::configuration(&data)?;
    config.plan.bilibili.use_gpu = true;
    schedule::save_with_cookies(
        &data,
        settings,
        config.plan,
        schedule::CookieChanges {
            youtube: Some(schedule::CookieChange::Replace(yt)),
            bilibili: Some(schedule::CookieChange::Replace(bili.clone())),
        },
    )?;
    followed(&data, false).await?;
    run(
        &data,
        Job::Channels {
            account_ids: None,
            days: 1,
        },
        || {},
    )
    .await?;
    for c in calls(&root)? {
        let args = c[2].as_array().unwrap();
        let p = args.iter().position(|v| v == "--cookies").unwrap();
        assert_eq!(args[p + 1], json!(bili.to_string_lossy()));
        if c[0] == "download" {
            assert!(args.contains(&json!("--gpu")));
            assert!(!args.contains(&json!("--cpu")));
        }
    }
    Ok(())
}

#[tokio::test]
async fn restricted_412_is_recorded_cooled_and_retried_without_youtube_cookies() -> ImportResult<()>
{
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::restricted_412_is_recorded_cooled_and_retried_without_youtube_cookies"
        ),
        "restricted",
    )?
    else {
        return Ok(());
    };
    let data = root.join("data");
    followed(&data, false).await?;
    let id = task_id(
        run(
            &data,
            Job::Channels {
                account_ids: None,
                days: 1,
            },
            || {},
        )
        .await?,
    );
    let task = details(&data, id)?;
    assert_eq!(task.task.status, TaskStatus::Success);
    let restriction = &task.attempts[0].restrictions[0];
    assert_eq!(
        restriction.reason,
        crate::models::bilibili::Restriction::RateLimit
    );
    assert!(!restriction.paused);
    assert_eq!(calls(&root)?.iter().filter(|c| c[0] == "list").count(), 2);
    Ok(())
}

#[tokio::test]
async fn failed_link_history_retry_resolves_canonical_bv_without_rewriting_original_status(
) -> ImportResult<()> {
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::failed_link_history_retry_resolves_canonical_bv_without_rewriting_original_status"
        ),
        "download-fail",
    )?
    else {
        return Ok(());
    };
    let data = root.join("data");
    let source = task_id(run(&data, Job::Link("https://b23.tv/abc123".into()), || {}).await?);
    assert_eq!(details(&data, source)?.task.status, TaskStatus::Failed);
    assert_eq!(
        details(&data, source)?.attempts[0]
            .target
            .video_id
            .as_deref(),
        Some(FIRST)
    );
    fs::write(root.join("mode"), "normal")?;
    let repaired = task_id(run(&data, Job::Retry(source), || {}).await?);
    assert_eq!(details(&data, repaired)?.task.source_task_id, Some(source));
    assert_eq!(details(&data, repaired)?.task.status, TaskStatus::Success);
    assert_eq!(details(&data, source)?.task.status, TaskStatus::Failed);
    assert!(details(&data, source)?.task.resolved);
    Ok(())
}

#[tokio::test]
async fn gpu_failure_never_falls_back_to_cpu_or_archives_empty_material() -> ImportResult<()> {
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::gpu_failure_never_falls_back_to_cpu_or_archives_empty_material"
        ),
        "gpu-fail",
    )?
    else {
        return Ok(());
    };
    let data = root.join("data");
    let (settings, mut config) = browser::configuration(&data)?;
    config.plan.bilibili.use_gpu = true;
    schedule::save_with_cookies(
        &data,
        settings,
        config.plan,
        schedule::CookieChanges {
            youtube: None,
            bilibili: Some(schedule::CookieChange::Keep),
        },
    )?;
    let id = task_id(run(&data, Job::Link(platform::video_url(FIRST)?), || {}).await?);
    assert_eq!(details(&data, id)?.task.status, TaskStatus::Failed);
    assert!(!Bilibili::open(&data)?.contains(FIRST)?);
    let downloads: Vec<_> = calls(&root)?
        .into_iter()
        .filter(|c| c[0] == "download")
        .collect();
    assert_eq!(downloads.len(), 1);
    assert!(downloads[0][2]
        .as_array()
        .unwrap()
        .contains(&json!("--gpu")));
    assert!(!downloads[0][2]
        .as_array()
        .unwrap()
        .contains(&json!("--cpu")));
    Ok(())
}

#[tokio::test]
async fn startup_recovery_interrupts_unfinished_bilibili_tasks_without_touching_archives(
) -> ImportResult<()> {
    let root = tempfile::tempdir()?;
    let data = root.path();
    let store = Bilibili::open(data)?;
    let (id, _) = store.start_task(
        &crate::models::bilibili::NewTask {
            kind: crate::models::bilibili::TaskKind::Link,
            trigger: crate::models::bilibili::TaskTrigger::Manual,
            source_task_id: None,
            planned_ms: None,
            started_ms: now_ms(),
        },
        &[crate::models::bilibili::AttemptTarget {
            stage: crate::models::bilibili::AttemptStage::Transcript,
            account_id: None,
            channel_id: None,
            video_id: Some(FIRST.into()),
            name: "合成目标".into(),
            window: None,
            automatic_retry: false,
        }],
    )?;
    store.begin_attempt(id, 1)?;
    crate::services::startup::recover_video_tasks(data)?;
    assert_eq!(details(data, id)?.task.status, TaskStatus::Interrupted);
    assert_eq!(
        details(data, id)?.attempts[0].result.status,
        AttemptStatus::Interrupted
    );
    Ok(())
}

#[test]
fn interaction_age_inclusive_natural_day_boundaries() -> ImportResult<()> {
    let day = date::parse("2026-12-20")?;
    for age in 0..=6 {
        let today = day + chrono::Days::new(age);
        assert_eq!(date::metric_due(day, today, None), age < 5);
        assert_eq!(date::metric_due(day, today, Some(today)), age < 2);
        assert_eq!(
            date::metric_due(day, today, Some(today - chrono::Days::new(1))),
            age < 5
        );
    }
    assert!(!date::metric_due(day, day - chrono::Days::new(1), None));
    Ok(())
}

#[tokio::test]
async fn archived_metric_cadence_and_manual_sync_do_not_retranscribe() -> ImportResult<()> {
    let Some(root) = fixture(
        concat!(
            module_path!(),
            "::archived_metric_cadence_and_manual_sync_do_not_retranscribe"
        ),
        "normal",
    )?
    else {
        return Ok(());
    };
    let data = root.join("data");
    followed(&data, true).await?;
    let today = chrono::Local::now().date_naive();
    let now = at_day(today);
    for offset in [0, 1, 2] {
        let job = scheduled(&data, now + offset, now + offset - 1)?;
        run(&data, Job::Scheduled(job), || {}).await?;
    }
    assert_eq!(metric_history(&data, FIRST)?.snapshots.len(), 3);
    let third = today + chrono::Days::new(2);
    assert!(date::metric_due(today, third, None));
    assert!(!date::metric_due(today, third, Some(third)));
    assert!(!date::metric_due(today, today + chrono::Days::new(5), None));
    let downloads = calls(&root)?.iter().filter(|c| c[0] == "download").count();
    sync_metrics(&data, FIRST, || {}).await?;
    assert_eq!(
        calls(&root)?.iter().filter(|c| c[0] == "download").count(),
        downloads
    );
    Ok(())
}
