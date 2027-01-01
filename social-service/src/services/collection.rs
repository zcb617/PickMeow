//! Entry point shared by on-demand collection and the scheduler. A scheduled
//! input has already claimed its own slot; manual X posts read only the collector settings.
use super::{account, archive, bilibili, browser, short_post, youtube};
use crate::services::archive::{article_service, ArticleService};
#[cfg(test)]
use crate::services::short_post::short_post_service;
use crate::services::short_post::ShortPostService;
use crate::{
    models::{
        collection::{AuthorCompletion, ManualResult, Progress, Request},
        schedule::CollectionKind,
        ImportResult,
    },
    platforms::{x, youtube::is_youtube_link},
};
pub use short_post::CollectionSource;
use short_post::LinkedPost;
use std::{collections::HashSet, ops::RangeInclusive, path::Path};

const DEFAULT_MANUAL_MINUTES: u32 = 60;

fn recent_window(minutes: Option<u32>, to_ms: i64) -> ImportResult<RangeInclusive<i64>> {
    let minutes = minutes.unwrap_or(DEFAULT_MANUAL_MINUTES);
    if minutes == 0 {
        return Err("采集时长必须为正整数".into());
    }
    Ok((to_ms - i64::from(minutes) * 60_000)..=to_ms)
}

pub enum Job {
    Manual(Request, CollectionSource),
    ScheduledArticles(archive::ScheduledRun),
    ScheduledYoutube(youtube::Prepared),
    ScheduledBilibili(bilibili::Prepared),
}

pub async fn run(
    data: &Path,
    port: Option<&Path>,
    batch: &archive::Batch,
    job: Job,
    progress: impl Fn(Progress) -> bool,
) -> ImportResult<Option<ManualResult>> {
    let changed = || batch.posts_progress();
    let result = match job {
        Job::ScheduledArticles(run) => {
            article_service().scheduled(batch, data, port, run).await?;
            return Ok(None);
        }
        Job::ScheduledYoutube(task) => {
            youtube::run(data, youtube::Job::Scheduled(task), || {
                batch.youtube_changed(None)
            })
            .await?;
            return Ok(None);
        }
        Job::ScheduledBilibili(task) => {
            bilibili::run(data, bilibili::Job::Scheduled(task), || {
                batch.bilibili_changed(None)
            })
            .await?;
            return Ok(None);
        }
        Job::Manual(Request::BilibiliChannels { account_ids, days }, _) => {
            bilibili::run(data, bilibili::Job::Channels { account_ids, days }, || {
                batch.bilibili_changed(None)
            })
            .await?
        }
        Job::Manual(Request::BilibiliRetry { task_id }, _) => {
            bilibili::run(data, bilibili::Job::Retry(task_id), || {
                batch.bilibili_changed(None)
            })
            .await?
        }
        Job::Manual(Request::BilibiliPart { bvid, part }, _) => {
            bilibili::run(data, bilibili::Job::Part { bvid, part }, || {
                batch.bilibili_changed(None)
            })
            .await?
        }
        Job::Manual(Request::Link(url), _)
            if crate::platforms::bilibili::is_bilibili_link(&url) =>
        {
            bilibili::run(data, bilibili::Job::Link(url), || {
                batch.bilibili_changed(None)
            })
            .await?
        }
        Job::Manual(Request::YoutubeChannels { account_ids, days }, _) => {
            youtube::run(data, youtube::Job::Channels { account_ids, days }, || {
                batch.youtube_changed(None)
            })
            .await?
        }
        Job::Manual(Request::YoutubeRetry { task_id }, _) => {
            youtube::run(data, youtube::Job::Retry(task_id), || {
                batch.youtube_changed(None)
            })
            .await?
        }
        Job::Manual(Request::Link(url), _) if is_youtube_link(&url) => {
            youtube::run(data, youtube::Job::Link(url), || {
                batch.youtube_changed(None)
            })
            .await?
        }
        Job::Manual(
            Request::Authors {
                mut content,
                article_minutes,
                post_minutes,
                mut authors,
            },
            source,
        ) => {
            super::browser::normalize_collection_scope(&mut content)?;
            if let Some(handles) = &mut authors {
                let mut seen = HashSet::new();
                handles.retain(|handle| seen.insert(handle.to_ascii_lowercase()));
                if handles.is_empty() {
                    return Err("请至少指定一位作者".into());
                }
            }
            let to_ms = chrono::Utc::now().timestamp_millis();
            let article_window = content
                .contains(&CollectionKind::Articles)
                .then(|| recent_window(article_minutes, to_ms))
                .transpose()?;
            let post_window = content
                .contains(&CollectionKind::Post)
                .then(|| recent_window(post_minutes, to_ms))
                .transpose()?;
            let post_config = post_window.as_ref().map(|_| {
                browser::configuration(data)
                    .map(|(settings, schedule)| short_post::PostSourceConfig {
                        collector: schedule.plan.post.collector,
                        settings,
                    })
                    .map_err(|_| "无法读取短文采集配置，请检查采集配置")
            });
            let articles = async {
                let window = article_window?;
                let result = if let Some([handle]) = authors.as_deref() {
                    let result = async {
                        let _lock = archive::job_lock()?;
                        account::require_collectable(data, handle)?;
                        article_service()
                            .sync_author(data, port, handle, window, &progress)
                            .await
                    }
                    .await;
                    let ended_ms = chrono::Utc::now().timestamp_millis();
                    progress(Progress::AuthorFinished { ended_ms });
                    result.map(|report| Some(Box::new(AuthorCompletion { report, ended_ms })))
                } else {
                    async {
                        let _lock = archive::job_lock()?;
                        article_service()
                            .execute_manual(batch, data, port, authors.as_deref(), window)
                            .await?;
                        Ok(None)
                    }
                    .await
                };
                Some(result)
            };
            let posts = async {
                let (window, config) = post_window.zip(post_config)?;
                Some(
                    async {
                        let service = source.service(data, Some(config?), port);
                        let lease = short_post::manual_lease(data)?;
                        service
                            .run_batch(
                                || {
                                    service
                                        .prepare_authors(data, lease, authors.as_deref(), window)
                                        .map(Some)
                                },
                                |waiting| batch.posts_browser_waiting(waiting),
                                changed,
                            )
                            .await?
                            .ok_or_else(|| "无法创建手动短文任务".into())
                    }
                    .await,
                )
            };
            let (articles, posts) = tokio::join!(articles, posts);
            ManualResult::Authors { articles, posts }
        }
        Job::Manual(Request::Link(url), source) => {
            let (id, handle) = x::parse_target(&url)?;
            account::require_collectable(data, &handle)?;
            let post = source
                .service(data, None, port)
                .lookup_link(&handle, &id)
                .await?;
            archive_link(data, port, &url, (id, &handle), post, changed, progress).await?
        }
    };
    Ok(Some(result))
}

pub(super) async fn scheduled_posts(
    data: &Path,
    port: Option<&Path>,
    batch: &archive::Batch,
    config: short_post::PostSourceConfig,
    prepare: impl FnOnce() -> ImportResult<Option<short_post::Prepared>>,
) -> ImportResult<()> {
    CollectionSource::default()
        .service(data, Some(config), port)
        .run_batch(
            prepare,
            |waiting| batch.posts_browser_waiting(waiting),
            || batch.posts_changed(None),
        )
        .await?;
    Ok(())
}

async fn archive_link(
    data: &Path,
    port: Option<&Path>,
    url: &str,
    (id, handle): (String, &str),
    post: LinkedPost,
    changed: impl Fn(),
    progress: impl Fn(Progress) -> bool,
) -> ImportResult<ManualResult> {
    let (content, existing, warnings) = match post {
        LinkedPost::Article => {
            let _lock = archive::job_lock()?;
            let item = article_service()
                .collect_with_progress(data, port, url, |waiting| {
                    progress(Progress::BrowserWaiting { waiting })
                })
                .await?;
            (CollectionKind::Articles, item.existing, item.missing)
        }
        LinkedPost::Short(post) => {
            let (settings, schedule) = browser::configuration(data)?;
            let service = CollectionSource::default().service(
                data,
                Some(short_post::PostSourceConfig {
                    collector: schedule.plan.post.collector,
                    settings,
                }),
                port,
            );
            let (existing, warning) = service.archive_link(data, handle, post, changed).await?;
            (
                CollectionKind::Post,
                existing,
                warning.into_iter().collect(),
            )
        }
    };
    Ok(ManualResult::Link {
        content,
        id,
        existing,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        batch::{TaskStatus, Trigger},
        short_post::{PostAuthor, ShortPost, TaskTrigger},
    };
    use std::fs;

    #[tokio::test]
    async fn archived_short_link_is_repeatable_and_never_changes_author_sync() -> ImportResult<()> {
        let dir = tempfile::tempdir()?;
        let data = dir.path();
        let account_id = account::follow(data, "https://x.com/one", "", "")?;
        let url = "https://x.com/one/status/707";
        let _listener = archive::mock_browser(data)?;
        let (settings, mut schedule) = browser::configuration(data)?;
        schedule.plan.post.collector = crate::models::schedule::PostCollector::XBrowser;
        super::super::schedule::save(data, settings, schedule.plan)?;
        let post = ShortPost {
            id: "707".into(),
            url: url.into(),
            text: "短文正文".into(),
            published_ms: 3_000,
            author: PostAuthor {
                handle: "one".into(),
                name: "One".into(),
                url: None,
            },
            media: vec![],
            metrics: Default::default(),
            replying_to: None,
            quote: None,
            reposted_by: None,
        };
        let db = crate::db::open(data)?;
        let sync = || {
            db.query_row("SELECT count(*) FROM account_sync", [], |r| {
                r.get::<_, i64>(0)
            })
        };
        assert_eq!(sync()?, 0);
        let save = || {
            archive_link(
                data,
                None,
                url,
                ("707".into(), "one"),
                LinkedPost::Short(Box::new(post.clone())),
                || {},
                |_| true,
            )
        };
        assert!(matches!(
            save().await?,
            ManualResult::Link {
                content: CollectionKind::Post,
                existing: false,
                ..
            }
        ));
        assert_eq!(sync()?, 0);
        db.execute(
            "INSERT INTO account_sync VALUES (?1,'post',1,100,111,'previous')",
            [account_id],
        )?;
        assert!(matches!(
            save().await?,
            ManualResult::Link {
                content: CollectionKind::Post,
                existing: true,
                ..
            }
        ));
        assert!(super::super::replies::list(data, "707")?.success.is_none());
        let saved_sync = db.query_row(
            "SELECT through_ms,last_attempt_ms,last_error FROM account_sync",
            [],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )?;
        assert_eq!(saved_sync, (100, 111, "previous".into()));
        assert_eq!(short_post_service().list_posts(data)?.len(), 1);
        let history = short_post_service().history(data, false)?;
        assert_eq!(history.iter().map(|t| t.added).collect::<Vec<_>>(), [0, 1]);
        assert!(history.iter().all(|t| t.trigger == TaskTrigger::Manual
            && t.status == TaskStatus::Success
            && t.post_id.as_deref() == Some("707")));
        assert!(article_service().history_list(data)?.operations.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn manual_posts_keep_the_chosen_source_through_a_configuration_save() -> ImportResult<()>
    {
        use crate::{
            models::schedule::PostCollector, platforms::x::short_post::xbrowser_fixture as fixture,
        };
        use serde_json::json;
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
            sync::atomic::{AtomicBool, Ordering},
        };

        let dir = tempfile::tempdir()?;
        let data = dir.path();
        let id = account::follow(data, "https://x.com/Target", "", "")?;
        let now = chrono::Utc::now() - chrono::TimeDelta::seconds(10);
        let mut post = fixture::post("101", "Target", 20);
        post["legacy"]["created_at"] = json!(now.format("%a %b %d %H:%M:%S %z %Y").to_string());
        let (settings, browser) = fixture::serve(
            "Target",
            fixture::Scenario::Pages(vec![fixture::page(vec![post], true)]),
        );
        let mut plan = super::super::schedule::configuration(data)?.plan;
        assert!(
            !plan.post.enabled,
            "manual collection must work with the timer disabled"
        );
        plan.post.collector = PostCollector::XBrowser;
        super::super::schedule::save(data, settings.clone(), plan.clone())?;

        let batch = archive::Batch::default();
        let switched = AtomicBool::new(false);
        let folder = data.to_owned();
        batch.watch(move |_| {
            if !switched.swap(true, Ordering::AcqRel) {
                let mut next = plan.clone();
                next.post.collector = PostCollector::FxEmbed;
                super::super::schedule::save(&folder, settings.clone(), next).unwrap();
            }
        });
        let fx = TcpListener::bind("127.0.0.1:0")?;
        let source = CollectionSource::with_loopback_fixture(fx.local_addr()?.port().try_into()?);
        let job = |authors| {
            Job::Manual(
                Request::Authors {
                    content: vec![CollectionKind::Post],
                    article_minutes: None,
                    post_minutes: Some(5),
                    authors,
                },
                source.clone(),
            )
        };
        assert!(matches!(
            run(data, None, &batch, job(Some(vec!["target".into()])), |_| {
                true
            })
            .await?,
            Some(ManualResult::Authors {
                articles: None,
                posts: Some(Ok(TaskStatus::Success))
            })
        ));
        let calls = browser.join().unwrap();
        assert_eq!((calls.bodies, calls.scrolls, calls.closed), (1, 0, true));
        assert!(calls.details.is_empty());
        short_post_service().set_favorite(data, "101", true)?;
        let settings = browser::load(data)?;
        let _browser_owner = browser::acquire(
            &settings,
            || true,
            || panic!("completed batch must release the browser"),
        )
        .await?
        .unwrap();

        let fx_server = std::thread::spawn(move || {
            let (mut socket, _) = fx.accept().unwrap();
            let mut lines = BufReader::new(&socket).lines();
            assert!(lines
                .next()
                .unwrap()
                .unwrap()
                .starts_with("GET /2/profile/Target/statuses?"));
            for line in lines {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            let body = json!({"results":[{"type":"status","provider":"twitter","id":"101",
                "url":"https://x.com/Target/status/101","text":"FxEmbed 正文","created_timestamp":now.timestamp(),
                "author":{"screen_name":"Target","name":"示例"}}],"cursor":null}).to_string();
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        assert!(matches!(
            tokio::time::timeout(
                std::time::Duration::from_secs(5),
                run(data, None, &batch, job(None), |_| true)
            )
            .await??,
            Some(ManualResult::Authors {
                posts: Some(Ok(TaskStatus::Success)),
                ..
            })
        ));
        fx_server.join().unwrap();
        let posts = short_post_service().list_posts(data)?;
        assert_eq!(posts.len(), 1);
        assert!(posts[0].favorite);
        assert_eq!(posts[0].post.text, "FxEmbed 正文");
        let checkpoint: i64 =
            crate::db::open(data)?
                .query_row("SELECT count(*) FROM account_sync", [], |row| row.get(0))?;
        assert_eq!(checkpoint, 0);
        account::set_collection_enabled(data, id, false)?;
        assert!(matches!(
            run(data, None, &batch, job(Some(vec!["Target".into()])), |_| {
                true
            })
            .await?,
            Some(ManualResult::Authors {
                posts: Some(Err(_)),
                ..
            })
        ));
        assert_eq!(short_post_service().history(data, false)?.len(), 2);
        Ok(())
    }

    #[test]
    fn manual_single_author_stop_during_browser_wait_is_not_a_failed_attempt() -> ImportResult<()> {
        let _serial = archive::JOB_TEST.lock().unwrap();
        tauri::async_runtime::block_on(async {
            let dir = tempfile::tempdir()?;
            let data = dir.path();
            account::follow(data, "https://x.com/one", "", "")?;
            let listener = archive::mock_browser(data)?;
            listener.set_nonblocking(true)?;
            let settings = browser::load(data)?;
            let _owner = browser::acquire(&settings, || true, || panic!("free"))
                .await?
                .unwrap();
            let job = Job::Manual(
                Request::Authors {
                    content: vec![CollectionKind::Articles],
                    article_minutes: None,
                    post_minutes: None,
                    authors: Some(vec!["one".into()]),
                },
                CollectionSource::default(),
            );
            let ended = std::cell::Cell::new(false);
            let result = run(data, None, &archive::Batch::default(), job, |event| {
                match event {
                    Progress::BrowserWaiting { waiting: true } => article_service().stop_author(),
                    Progress::AuthorFinished { .. } => ended.set(true),
                    _ => panic!("collection did not start"),
                }
                true
            })
            .await?;
            assert!(matches!(result, Some(ManualResult::Authors {
                articles: Some(Err(error)), posts: None,
            }) if error.is::<browser::WaitStopped>()));
            assert!(ended.get());
            assert!(article_service().history_list(data)?.operations.is_empty());
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
            Ok(())
        })
    }

    #[test]
    fn invalid_short_post_settings_do_not_discard_the_manual_article_result() -> ImportResult<()> {
        use serde_json::json;
        let _serial = archive::JOB_TEST.lock().unwrap();
        let dir = tempfile::tempdir()?;
        let data = dir.path();
        account::follow(data, "https://x.com/one", "", "")?;
        let listener = archive::mock_browser(data)?;
        let file = data.join("browser.json");
        let mut saved: serde_json::Value = serde_json::from_slice(&fs::read(&file)?)?;
        saved["schedule"]["post"]["collector"] = json!("unrecognized");
        fs::write(file, saved.to_string())?;
        let browser = std::thread::spawn(move || {
            archive::serve_tab(
                &listener,
                "https://x.com/one/articles",
                json!({"rows":[],"unverified":0,"empty":true,"loading":false,"y":0}),
            )
        });
        let result = tauri::async_runtime::block_on(run(
            data,
            None,
            &archive::Batch::default(),
            Job::Manual(
                Request::Authors {
                    content: vec![CollectionKind::Articles, CollectionKind::Post],
                    article_minutes: None,
                    post_minutes: None,
                    authors: Some(vec!["one".into()]),
                },
                CollectionSource::default(),
            ),
            |_| true,
        ))?;
        browser.join().unwrap();
        assert!(matches!(
            result,
            Some(ManualResult::Authors {
                articles: Some(Ok(Some(_))),
                posts: Some(Err(_))
            })
        ));
        assert!(short_post_service().history(data, false)?.is_empty());
        Ok(())
    }

    #[test]
    fn mixed_specified_authors_keep_the_subset_in_history_and_retry() -> ImportResult<()> {
        use crate::models::batch::{Event, Outcome, RunState};
        use serde_json::json;
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
        };

        let _serial = archive::JOB_TEST.lock().unwrap();
        let dir = tempfile::tempdir()?;
        let data = dir.path();
        let one = account::follow(data, "https://x.com/One", "", "")?;
        account::follow(data, "https://x.com/two", "", "")?;
        account::follow(data, "https://x.com/omitted", "", "")?;
        let db = crate::db::open(data)?;
        db.execute(
            "INSERT INTO account_sync VALUES (?1,'article',0,9007199254740991,33,'previous')",
            [one],
        )?;
        let short_source = TcpListener::bind("127.0.0.1:0")?;
        let port = short_source.local_addr()?.port().try_into()?;
        let short_fixture = std::thread::spawn(move || {
            for handle in ["two", "One"] {
                let (mut stream, _) = short_source.accept().unwrap();
                let mut lines = BufReader::new(&stream).lines();
                let request = lines.next().unwrap().unwrap();
                assert!(request.starts_with(&format!("GET /2/profile/{handle}/statuses?")));
                for line in lines {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                let body = r#"{"results":[],"cursor":null}"#;
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        let listener = archive::mock_browser(data)?;
        let fixture = std::thread::spawn(move || {
            let failed = json!({"error":"未核实专栏"});
            let empty = json!({"rows":[],"unverified":0,"empty":true,"loading":false,"y":0});
            for (handle, page) in [
                ("two", failed.clone()),
                ("One", empty.clone()),
                ("two", failed),
                ("two", empty),
            ] {
                archive::serve_tab(&listener, &format!("https://x.com/{handle}/articles"), page);
            }
        });
        let batch = archive::Batch::default();
        let (send, events) = std::sync::mpsc::channel();
        batch.watch(move |event| send.send(event).unwrap());
        let result = tauri::async_runtime::block_on(run(
            data,
            None,
            &batch,
            Job::Manual(
                Request::Authors {
                    content: vec![CollectionKind::Post, CollectionKind::Articles],
                    article_minutes: Some(17),
                    post_minutes: Some(5),
                    authors: Some(vec!["TWO".into(), "one".into(), "two".into()]),
                },
                CollectionSource::with_loopback_fixture(port),
            ),
            |_| panic!("a specified batch must not send single-author progress"),
        ))?;
        assert!(matches!(
            result,
            Some(ManualResult::Authors {
                articles: Some(Ok(None)),
                posts: Some(Ok(TaskStatus::Success))
            })
        ));
        assert!(events.try_iter().any(|event| matches!(event, Event::Start {
            specified: true, handles, ..
        } if handles == ["two", "One"])));
        let long = article_service().history_list(data)?.records.pop().unwrap();
        let short = short_post_service().history(data, true)?.pop().unwrap();
        assert_eq!(long.state, RunState::Finished);
        assert!(long.round.trigger == Trigger::Manual && long.round.specified);
        assert_eq!(long.round.handles, ["two", "One"]);
        assert_eq!(long.unresolved, ["two"]);
        assert_eq!((short.trigger, short.success), (TaskTrigger::Manual, 2));
        assert_eq!(short.to_ms, long.round.started);
        assert_eq!(short.to_ms - short.from_ms, 5 * 60_000);
        let attempts = article_service().details(data, long.id)?;
        let report = attempts
            .iter()
            .find_map(|attempt| attempt.report.as_ref())
            .unwrap();
        assert_eq!(report.to, long.round.started);
        assert_eq!(report.to - report.from, 17 * 60_000);
        let details = short_post_service().details(data, short.id)?;
        assert_eq!(
            details
                .iter()
                .map(|row| row.handle.as_str())
                .collect::<Vec<_>>(),
            ["One", "two"]
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM account_sync", [], |r| r
                .get::<_, u32>(0))?,
            1
        );
        assert_eq!(db.query_row(
            "SELECT through_ms,last_attempt_ms,last_error FROM account_sync WHERE account_id=?1 AND content_type='article'",
            [one],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)),
        )?, (9007199254740991, 33, "previous".into()));
        short_fixture.join().unwrap();

        tauri::async_runtime::block_on(article_service().execute_from(
            &batch,
            data,
            None,
            Trigger::Retry,
            Some(long.id),
        ))?;
        fixture.join().unwrap();
        let history = article_service().history_list(data)?;
        assert_eq!(history.records[0].round.source, Some(long.id));
        assert_eq!(history.records[0].round.handles, ["two"]);
        assert_eq!(history.records[0].round.outcomes["two"], Outcome::Complete);
        assert!(history.records[1].unresolved.is_empty());
        assert_eq!(history.records[1].round.outcomes["two"], Outcome::Failed);
        Ok(())
    }

    #[test]
    fn specified_roster_with_ineligible_author_never_creates_either_task() -> ImportResult<()> {
        let _serial = archive::JOB_TEST.lock().unwrap();
        let dir = tempfile::tempdir()?;
        let data = dir.path();
        account::follow(data, "https://x.com/one", "", "")?;
        let paused = account::follow(data, "https://x.com/paused", "", "")?;
        account::set_collection_enabled(data, paused, false)?;
        let batch = archive::Batch::default();
        for (handles, message) in [
            (vec!["one", "paused"], "该作者已暂停采集"),
            (vec!["one", "missing"], "作者不在 X 关注名单中"),
            (vec!["paused", "PAUSED"], "该作者已暂停采集"),
            (vec!["missing"], "作者不在 X 关注名单中"),
        ] {
            let result = tauri::async_runtime::block_on(run(
                data,
                None,
                &batch,
                Job::Manual(
                    Request::Authors {
                        content: vec![CollectionKind::Post, CollectionKind::Articles],
                        article_minutes: None,
                        post_minutes: None,
                        authors: Some(handles.into_iter().map(String::from).collect()),
                    },
                    CollectionSource::default(),
                ),
                |event| {
                    assert!(matches!(event, Progress::AuthorFinished { .. }));
                    true
                },
            ))?;
            let Some(ManualResult::Authors {
                articles: Some(Err(articles)),
                posts: Some(Err(posts)),
            }) = result
            else {
                panic!("both branches must reject the ineligible author")
            };
            assert_eq!(articles.to_string(), message);
            assert_eq!(posts.to_string(), message);
        }
        let history = article_service().history_list(data)?;
        assert!(history.records.is_empty());
        assert!(history.operations.is_empty());
        assert!(short_post_service().history(data, false)?.is_empty());
        Ok(())
    }

    #[test]
    fn classified_article_failure_does_not_fall_back_to_short_archive() -> ImportResult<()> {
        let _serial = archive::JOB_TEST.lock().unwrap();
        let dir = tempfile::tempdir()?;
        let data = dir.path();
        account::follow(data, "https://x.com/one", "", "")?;
        // A browser configuration error should occur after routing to the article Service.
        fs::write(data.join("browser.json"), "broken")?;
        let result = tauri::async_runtime::block_on(archive_link(
            data,
            None,
            "https://x.com/one/status/707",
            ("707".into(), "one"),
            LinkedPost::Article,
            || {},
            |_| true,
        ));
        assert!(result.is_err());
        assert!(short_post_service().history(data, false)?.is_empty());
        assert!(short_post_service().list_posts(data)?.is_empty());
        let history = article_service().history_list(data)?;
        assert_eq!(history.operations.len(), 1);
        assert_eq!(history.operations[0].kind, "article");
        assert_eq!(history.operations[0].outcome, "failed");
        Ok(())
    }
}
