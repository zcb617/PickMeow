pub(crate) use social_dto::contracts;
use social_service::services::short_post::{short_post_service, ShortPostService};

use self::contracts::about::AboutInfo;
use self::contracts::{
    ApiResponse, ArticleDto, ArticleRow, ArticleVersionDto, BatchAttempt, BatchEvent, BatchHistory,
    BatchMediaProgress, BatchMediaResult, CommandResult, FollowDto, ImportProgress, ImportReport,
    JsInteger, MediaRepairDto, MetricHistory, PostAuthorRecordDto, PostTaskDto, RepairProgressDto,
    ReplyListDto, ResyncResultDto, SearchHitDto, ShortPostDto,
};
use crate::{
    models::{
        account::Profile, archive::Account, batch, browser::Settings, schedule::CollectionSettings,
        ImportResult,
    },
    services::{
        account, archive, bilibili, browser, collection, harness as agents, schedule, startup,
        sync_settings, window, youtube,
    },
};
use social_service::services::archive::{article_service, ArticleService};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use tauri::{
    ipc::{Channel, Response},
    AppHandle, Manager,
};
use tauri_plugin_dialog::DialogExt;

pub(crate) struct DataRoot(pub PathBuf);

use self::contracts::api::{
    ApiServiceStateDto, HarnessBatchResultDto, HarnessItemDto, HarnessOverviewDto,
    HarnessSyncRequest, SaveApiServiceRequest,
};
use self::contracts::article_video::ArticleVideoPlaybackDto;
use self::contracts::bilibili::{
    BilibiliChannelDto, BilibiliMetricHistoryDto, BilibiliProfileDto, BilibiliRunStateDto,
    BilibiliTaskDetailsDto, BilibiliTaskDto, BilibiliVideoDetailDto, BilibiliVideoDto,
    BilibiliVideoQuery,
};
use self::contracts::collection::{
    CollectRequest, CollectResult, CollectionProgress, SaveCollectionPlan,
};
use self::contracts::startup::{StartupStateDto, UpdateStartupRequest};
use self::contracts::sync_settings::SyncSettingsDto;
use self::contracts::window::{UpdateWindowSettingsRequest, WindowSettingsDto};
use self::contracts::youtube::{
    YoutubeMetricHistoryDto, YoutubeTaskDetailsDto, YoutubeTaskDto, YoutubeVideoDetailDto,
    YoutubeVideoDto, YoutubeVideoQuery,
};
use crate::models::{api::ApiServiceRuntime, harness::HarnessEnv};
use crate::models::{runtime::RuntimeConfig, startup::StartupEnv};
use social_api::{ApiServerHandle, ArticleVideoServer};

#[derive(Default)]
pub(crate) struct WindowClosePolicy {
    pub close_to_tray: std::sync::Arc<AtomicBool>,
    // 保证并发请求的落盘顺序和进程内生效顺序相同。
    pub save_lock: std::sync::Mutex<()>,
}

use crate::models::updates::{UpdateAction, UpdateSettings, UpdateStatus};
type Updater = std::sync::Arc<crate::services::updates::Updater>;
type YtdManager = std::sync::Arc<crate::services::ytd::YtdManager>;
use crate::models::ytd::YtdStatus;

#[tauri::command]
pub fn ytd_status(manager: tauri::State<'_, YtdManager>) -> CommandResult<YtdStatus> {
    Ok(ApiResponse::success(manager.status()))
}

#[tauri::command]
pub async fn check_ytd_update(
    updater: tauri::State<'_, Updater>,
    manager: tauri::State<'_, YtdManager>,
) -> CommandResult<YtdStatus> {
    ApiResponse::from_result(updater.check_ytd(&manager).await.map_err(|e| e.to_string()))
}

#[tauri::command]
pub async fn update_ytd(manager: tauri::State<'_, YtdManager>) -> CommandResult<YtdStatus> {
    ApiResponse::from_result(manager.update().await.map_err(|e| e.to_string()))
}

#[tauri::command]
pub fn update_status(updater: tauri::State<'_, Updater>) -> CommandResult<UpdateStatus> {
    Ok(ApiResponse::success(updater.status()))
}

#[tauri::command]
pub async fn configure_updates(
    updater: tauri::State<'_, Updater>,
    manager: tauri::State<'_, YtdManager>,
    request: UpdateSettings,
) -> CommandResult<()> {
    ApiResponse::from_result(
        updater
            .configure_with_ytd(request, &manager)
            .await
            .map_err(|e| e.to_string()),
    )
}

#[tauri::command]
pub async fn run_update<R: tauri::Runtime>(
    app: AppHandle<R>,
    updater: tauri::State<'_, Updater>,
    action: UpdateAction,
) -> CommandResult<()> {
    let result = updater.run(action, move || app.exit(0)).await;
    ApiResponse::from_result(result.map_err(|e| e.to_string()))
}

#[tauri::command]
pub fn about_info(updater: tauri::State<'_, Updater>) -> CommandResult<AboutInfo> {
    let revision = env!("SOCIAL_BUILD_REVISION");
    Ok(ApiResponse::success(AboutInfo {
        version: updater.current_version(),
        revision: (!revision.is_empty()).then_some(revision),
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        development: !RuntimeConfig::is_release(),
    }))
}

#[tauri::command]
pub async fn open_project_home() -> CommandResult<()> {
    const ERROR: &str = "无法在系统浏览器中打开 GitHub 项目";
    let opened = tauri::async_runtime::spawn_blocking(browser::open_project_home)
        .await
        .map_err(|_| ERROR)?;
    ApiResponse::from_result(opened.map_err(|_| ERROR))
}

#[tauri::command]
pub async fn window_settings(data: tauri::State<'_, DataRoot>) -> CommandResult<WindowSettingsDto> {
    ApiResponse::from_result(window::load(&data.0).map(Into::into))
}

#[tauri::command]
pub async fn update_window_settings(
    data: tauri::State<'_, DataRoot>,
    policy: tauri::State<'_, WindowClosePolicy>,
    request: UpdateWindowSettingsRequest,
) -> CommandResult<WindowSettingsDto> {
    let _guard = policy.save_lock.lock().map_err(|_| "窗口设置保存锁异常")?;
    let saved = window::save(&data.0, request.into())?;
    policy
        .close_to_tray
        .store(saved.close_to_tray, Ordering::Release);
    Ok(ApiResponse::success(saved.into()))
}

#[tauri::command]
pub async fn sync_settings(data: tauri::State<'_, DataRoot>) -> CommandResult<SyncSettingsDto> {
    ApiResponse::from_result(
        sync_settings::load(&data.0)
            .map(Into::into)
            .map_err(|e| e.to_string()),
    )
}

#[tauri::command]
pub async fn update_sync_settings(
    data: tauri::State<'_, DataRoot>,
    request: SyncSettingsDto,
) -> CommandResult<SyncSettingsDto> {
    ApiResponse::from_result(
        sync_settings::save(&data.0, request.into())
            .map(Into::into)
            .map_err(|e| e.to_string()),
    )
}

#[tauri::command]
pub async fn startup_settings<R: tauri::Runtime>(
    app: AppHandle<R>,
) -> CommandResult<StartupStateDto> {
    ApiResponse::from_result(
        startup::state(&app.state::<StartupEnv>(), RuntimeConfig::get()).map(Into::into),
    )
}

#[tauri::command]
pub async fn update_startup_settings<R: tauri::Runtime>(
    app: AppHandle<R>,
    request: UpdateStartupRequest,
) -> CommandResult<StartupStateDto> {
    ApiResponse::from_result(
        startup::update(
            &app.state::<StartupEnv>(),
            RuntimeConfig::get(),
            request.into(),
        )
        .map(Into::into),
    )
}

#[tauri::command]
pub async fn api_service_state(
    server: tauri::State<'_, ApiServerHandle>,
) -> CommandResult<ApiServiceStateDto> {
    Ok(ApiResponse::success(server.state().await.into()))
}
#[tauri::command]
pub async fn save_api_service_settings(
    server: tauri::State<'_, ApiServerHandle>,
    request: SaveApiServiceRequest,
) -> CommandResult<ApiServiceStateDto> {
    ApiResponse::from_result(server.save(request.into()).await.map(Into::into))
}

async fn harness_job<T: Send + 'static>(
    app: AppHandle<impl tauri::Runtime>,
    job: impl FnOnce(&Path, &HarnessEnv) -> Result<T, String> + Send + 'static,
) -> CommandResult<T> {
    let env = app.state::<HarnessEnv>().inner().clone();
    ApiResponse::from_result(background(app, move |data| job(data, &env).map_err(Into::into)).await)
}
#[tauri::command]
pub async fn harness_status<R: tauri::Runtime>(
    app: AppHandle<R>,
) -> CommandResult<HarnessOverviewDto> {
    let running = matches!(
        app.state::<ApiServerHandle>().state().await.1,
        ApiServiceRuntime::Running(_)
    );
    harness_job(app, move |data, env| {
        agents::inspect_all(data, env, running).map(Into::into)
    })
    .await
}
#[tauri::command]
pub async fn sync_harness<R: tauri::Runtime>(
    app: AppHandle<R>,
    harness: HarnessSyncRequest,
) -> CommandResult<HarnessItemDto> {
    harness_job(app, move |data, env| {
        agents::sync_one(data, env, harness).map(Into::into)
    })
    .await
}
#[tauri::command]
pub async fn sync_all_harnesses<R: tauri::Runtime>(
    app: AppHandle<R>,
) -> CommandResult<HarnessBatchResultDto> {
    harness_job(app, |data, env| {
        agents::sync_all_installed(data, env).map(Into::into)
    })
    .await
}
#[tauri::command]
pub async fn remove_harness<R: tauri::Runtime>(
    app: AppHandle<R>,
    harness: HarnessSyncRequest,
) -> CommandResult<HarnessItemDto> {
    harness_job(app, move |data, env| {
        agents::remove_one(data, env, harness).map(Into::into)
    })
    .await
}

async fn background<T: Send + 'static>(
    app: AppHandle<impl tauri::Runtime>,
    task: impl FnOnce(&Path) -> ImportResult<T> + Send + 'static,
) -> Result<T, String> {
    let data = app.state::<DataRoot>().0.clone();
    tauri::async_runtime::spawn_blocking(move || task(&data))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

fn send_projected<E, P>(
    channel: &Channel<P>,
    event: E,
    invalid: &Cell<Option<&'static str>>,
) -> bool
where
    P: TryFrom<E, Error = &'static str> + serde::Serialize,
{
    match P::try_from(event) {
        Ok(payload) => channel.send(payload).is_ok(),
        Err(reason) => {
            // A projection error is not a stop request or a disconnected listener.
            invalid.set(Some(reason));
            true
        }
    }
}

fn finish_projected_job<T>(
    result: Result<T, &'static str>,
    invalid: Cell<Option<&'static str>>,
) -> ImportResult<T> {
    match (result, invalid.into_inner()) {
        (Ok(value), None) => Ok(value),
        (Err(reason), _) | (Ok(_), Some(reason)) => Err(format!(
            "任务已结束，但进度或结果无法显示：{reason}。请刷新核对，勿重复执行"
        )
        .into()),
    }
}

#[tauri::command]
pub async fn browser_settings<R: tauri::Runtime>(app: AppHandle<R>) -> CommandResult<Settings> {
    ApiResponse::from_result(background(app, browser::load).await)
}

#[tauri::command]
pub async fn collection_settings<R: tauri::Runtime>(
    app: AppHandle<R>,
) -> CommandResult<CollectionSettings> {
    ApiResponse::from_result(background(app, schedule::configuration).await)
}

#[derive(Default)]
pub(crate) struct PendingCookies(
    std::sync::Mutex<Option<PathBuf>>,
    std::sync::Mutex<Option<PathBuf>>,
);

#[cfg(test)]
pub(crate) struct CookieSelection(pub Option<PathBuf>);

fn pick_cookie_file<R: tauri::Runtime>(
    window: &tauri::WebviewWindow<R>,
    title: &str,
) -> Option<tauri_plugin_dialog::FilePath> {
    #[cfg(test)]
    if let Some(selection) = window.try_state::<CookieSelection>() {
        return selection.0.clone().map(tauri_plugin_dialog::FilePath::Path);
    }
    window
        .dialog()
        .file()
        .set_parent(window)
        .set_title(title)
        .blocking_pick_file()
}

#[tauri::command]
pub async fn select_youtube_cookies<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
) -> CommandResult<Option<String>> {
    ApiResponse::from_result(
        background(window.app_handle().clone(), move |_| {
            let Some(file) = pick_cookie_file(&window, "选择 YouTube Cookies 文件") else {
                return Ok(None);
            };
            let path = file.into_path()?;
            let name = path
                .file_name()
                .ok_or("请选择 Cookies 文件")?
                .to_string_lossy()
                .into_owned();
            *window.state::<PendingCookies>().0.lock().unwrap() = Some(path);
            Ok(Some(name))
        })
        .await,
    )
}

#[tauri::command]
pub async fn select_bilibili_cookies<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
) -> CommandResult<Option<String>> {
    ApiResponse::from_result(
        background(window.app_handle().clone(), move |_| {
            let Some(file) = pick_cookie_file(&window, "选择 B 站 Cookies 文件") else {
                return Ok(None);
            };
            let path = file.into_path()?;
            let name = path
                .file_name()
                .ok_or("请选择 Cookies 文件")?
                .to_string_lossy()
                .into_owned();
            *window.state::<PendingCookies>().1.lock().unwrap() = Some(path);
            Ok(Some(name))
        })
        .await,
    )
}

async fn archive_job<T: Send + 'static>(
    app: AppHandle<impl tauri::Runtime>,
    task: impl FnOnce(&Path) -> ImportResult<T> + Send + 'static,
) -> Result<T, String> {
    background(app, move |data| archive::with_job(|| task(data))).await
}

#[tauri::command]
pub async fn collection_accounts<R: tauri::Runtime>(
    app: AppHandle<R>,
) -> CommandResult<Vec<Account>> {
    ApiResponse::from_result(background(app, account::accounts).await)
}

#[tauri::command]
pub async fn list_follows<R: tauri::Runtime>(app: AppHandle<R>) -> CommandResult<Vec<FollowDto>> {
    ApiResponse::from_result(
        background(app, account::list)
            .await?
            .into_iter()
            .map(|follow| FollowDto::try_from(follow).map_err(String::from))
            .collect::<Result<_, _>>(),
    )
}

#[tauri::command]
pub fn parse_profile(url: String) -> CommandResult<Profile> {
    ApiResponse::from_result(account::parse_profile(&url).map_err(|e| e.to_string()))
}

#[tauri::command]
pub async fn follow<R: tauri::Runtime>(
    app: AppHandle<R>,
    url: String,
    name: String,
    notes: String,
    youtube_enabled: Option<bool>,
    bilibili_enabled: Option<bool>,
) -> CommandResult<JsInteger> {
    let id = background(app, move |data| {
        tauri::async_runtime::block_on(account::follow_with_platforms(
            data,
            &url,
            &name,
            &notes,
            youtube_enabled,
            bilibili_enabled,
        ))
    })
    .await?;
    ApiResponse::from_result(
        JsInteger::try_from(id)
            .map_err(|e| format!("已添加关注，{e}。请刷新关注列表核对，勿重复添加")),
    )
}

#[tauri::command]
pub async fn refresh_youtube_profile<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: JsInteger,
) -> CommandResult<()> {
    ApiResponse::from_result(
        background(app, move |data| {
            tauri::async_runtime::block_on(account::refresh_youtube_profile(data, id.get()))
        })
        .await,
    )
}

#[tauri::command]
pub async fn youtube_avatars<R: tauri::Runtime>(
    app: AppHandle<R>,
) -> CommandResult<std::collections::BTreeMap<String, String>> {
    ApiResponse::from_result(background(app, account::youtube_avatars).await)
}

#[tauri::command]
pub async fn edit_follow<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: JsInteger,
    name: String,
    notes: String,
) -> CommandResult<()> {
    ApiResponse::from_result(
        background(app, move |data| {
            account::edit(data, id.get(), &name, &notes)
        })
        .await,
    )
}

#[tauri::command]
pub async fn unfollow<R: tauri::Runtime>(app: AppHandle<R>, id: JsInteger) -> CommandResult<()> {
    ApiResponse::from_result(background(app, move |data| account::unfollow(data, id.get())).await)
}

#[tauri::command]
pub async fn set_collection_enabled<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: JsInteger,
    enabled: bool,
) -> CommandResult<()> {
    ApiResponse::from_result(
        background(app, move |data| {
            account::set_collection_enabled(data, id.get(), enabled)
        })
        .await,
    )
}

#[tauri::command]
pub async fn open_profile<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: JsInteger,
) -> CommandResult<()> {
    ApiResponse::from_result(
        background(app, move |data| account::open_profile(data, id.get())).await,
    )
}

#[tauri::command]
pub async fn save_collection_settings<R: tauri::Runtime>(
    app: AppHandle<R>,
    settings: Settings,
    plan: SaveCollectionPlan,
) -> CommandResult<()> {
    use self::contracts::collection::CookieAction;
    let action = plan.cookie_action;
    let supplied_bilibili = plan.includes_bilibili();
    let bilibili_action = plan.bilibili_cookie_action;
    let pending = app.state::<PendingCookies>().0.lock().unwrap().clone();
    let bilibili_pending = app.state::<PendingCookies>().1.lock().unwrap().clone();
    let (plan, supplied_youtube) = plan.into_plan();
    ApiResponse::from_result(
        background(app, move |dir| {
            if supplied_youtube || supplied_bilibili {
                let bilibili = if supplied_bilibili {
                    Some(match bilibili_action {
                        None => schedule::CookieChange::Keep,
                        Some(CookieAction::Clear) => schedule::CookieChange::Clear,
                        Some(CookieAction::Replace) => schedule::CookieChange::Replace(
                            bilibili_pending.ok_or("请重新选择 B 站 Cookies 文件")?,
                        ),
                    })
                } else {
                    None
                };
                let change = match action {
                    None => schedule::CookieChange::Keep,
                    Some(CookieAction::Clear) => schedule::CookieChange::Clear,
                    Some(CookieAction::Replace) => {
                        schedule::CookieChange::Replace(pending.ok_or("请重新选择 Cookies 文件")?)
                    }
                };
                schedule::save_with_cookies(
                    dir,
                    settings,
                    plan,
                    schedule::CookieChanges {
                        youtube: supplied_youtube.then_some(change),
                        bilibili,
                    },
                )
            } else {
                schedule::save_legacy(dir, settings, plan)
            }
        })
        .await,
    )
}

#[tauri::command]
pub fn watch_batch<R: tauri::Runtime>(
    app: AppHandle<R>,
    progress: Channel<BatchEvent>,
) -> CommandResult<()> {
    app.state::<archive::Batch>().watch(move |event| {
        let payload =
            BatchEvent::try_from(event).unwrap_or_else(|reason| BatchEvent::ProgressError {
                message: format!("采集进度无法显示：{reason}，请刷新任务历史核对"),
            });
        // Closing the observing window must not cancel background collection.
        let _ = progress.send(payload);
    });
    Ok(ApiResponse::success(()))
}

#[tauri::command]
pub fn control_batch(
    batch: tauri::State<'_, archive::Batch>,
    action: batch::Control,
) -> CommandResult<()> {
    article_service().control(&batch, action);
    Ok(ApiResponse::success(()))
}

#[tauri::command]
pub async fn batch_history<R: tauri::Runtime>(app: AppHandle<R>) -> CommandResult<BatchHistory> {
    let history = background(app, |data| article_service().task_history(data)).await?;
    ApiResponse::from_result(history.try_into().map_err(String::from))
}

#[tauri::command]
pub async fn short_post_history<R: tauri::Runtime>(
    app: AppHandle<R>,
    latest_only: bool,
) -> CommandResult<Vec<PostTaskDto>> {
    let tasks = background(app, move |data| {
        short_post_service().history(data, latest_only)
    })
    .await?;
    ApiResponse::from_result(
        tasks
            .into_iter()
            .map(|t| PostTaskDto::try_from(t).map_err(String::from))
            .collect::<Result<_, _>>(),
    )
}

#[tauri::command]
pub async fn short_post_details<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: JsInteger,
) -> CommandResult<Vec<PostAuthorRecordDto>> {
    let authors = background(app, move |data| {
        short_post_service().details(data, id.get())
    })
    .await?;
    ApiResponse::from_result(
        authors
            .into_iter()
            .map(|a| PostAuthorRecordDto::try_from(a).map_err(String::from))
            .collect::<Result<_, _>>(),
    )
}

#[tauri::command]
pub async fn youtube_history<R: tauri::Runtime>(
    app: AppHandle<R>,
) -> CommandResult<Vec<YoutubeTaskDto>> {
    Ok(ApiResponse::success(
        background(app, youtube::history)
            .await?
            .into_iter()
            .map(YoutubeTaskDto::try_from)
            .collect::<Result<_, _>>()?,
    ))
}

#[tauri::command]
pub async fn youtube_details<R: tauri::Runtime>(
    app: AppHandle<R>,
    task_id: JsInteger,
) -> CommandResult<YoutubeTaskDetailsDto> {
    let details = background(app, move |data| {
        let id = task_id.get();
        Ok((youtube::details(data, id)?, youtube::run_state(data, id)))
    })
    .await?;
    Ok(ApiResponse::success(details.try_into()?))
}

#[tauri::command]
pub fn control_youtube(
    data: tauri::State<'_, DataRoot>,
    batch: tauri::State<'_, archive::Batch>,
    task_id: JsInteger,
    action: batch::Control,
) -> CommandResult<()> {
    youtube::control(&data.0, task_id.get(), action).map_err(|e| e.to_string())?;
    batch.youtube_changed(None);
    Ok(ApiResponse::success(()))
}

#[tauri::command]
pub async fn batch_details<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: JsInteger,
) -> CommandResult<Vec<BatchAttempt>> {
    let attempts = background(app, move |data| article_service().details(data, id.get())).await?;
    ApiResponse::from_result(
        attempts
            .into_iter()
            .map(|a| BatchAttempt::try_from(a).map_err(String::from))
            .collect::<Result<_, _>>(),
    )
}

#[tauri::command]
pub async fn short_post_screenshot<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: JsInteger,
    handle: String,
) -> Result<Response, String> {
    background(app, move |data| {
        short_post_service().screenshot(data, id.get(), &handle)
    })
    .await
    .map(Response::new)
}

#[tauri::command]
pub async fn batch_screenshot<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: JsInteger,
    sequence: JsInteger,
    index: JsInteger,
) -> Result<Response, String> {
    let (sequence, index) = (sequence.index()?, index.index()?);
    background(app, move |data| {
        article_service().screenshot(data, id.get(), sequence, index)
    })
    .await
    .map(Response::new)
}

#[tauri::command]
pub async fn collect_batch<R: tauri::Runtime>(
    app: AppHandle<R>,
    retry: bool,
    source: Option<JsInteger>,
) -> CommandResult<()> {
    let port = port_file(&app);
    ApiResponse::from_result(
        archive_job(app.clone(), move |data| {
            let batch = app.state::<archive::Batch>();
            let trigger = if retry {
                batch::Trigger::Retry
            } else {
                batch::Trigger::Manual
            };
            tauri::async_runtime::block_on(article_service().execute_from(
                &batch,
                data,
                port.as_deref(),
                trigger,
                source.map(JsInteger::get),
            ))
        })
        .await,
    )
}

fn archive_waiting<R: tauri::Runtime>(app: &AppHandle<R>) -> impl Fn(bool) -> bool + use<R> {
    let app = app.clone();
    move |waiting| {
        if let Some(batch) = app.try_state::<archive::Batch>() {
            batch.browser_waiting(waiting);
        }
        true
    }
}

#[tauri::command]
pub async fn repair_batch_media<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: JsInteger,
    progress: Channel<BatchMediaProgress>,
) -> CommandResult<BatchMediaResult> {
    let port = port_file(&app);
    let waiting = archive_waiting(&app);
    ApiResponse::from_result(
        archive_job(app, move |data| {
            let invalid = Cell::new(None);
            let result = tauri::async_runtime::block_on(article_service().repair_batch_media(
                data,
                port.as_deref(),
                id.get(),
                |event| {
                    send_projected(&progress, event, &invalid);
                },
                waiting,
            ))?;
            finish_projected_job(result.try_into(), invalid)
        })
        .await,
    )
}

#[tauri::command]
pub async fn metric_history<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
) -> CommandResult<MetricHistory> {
    let history = background(app, move |data| article_service().history(data, &id)).await?;
    ApiResponse::from_result(history.try_into().map_err(String::from))
}

#[tauri::command]
pub async fn sync_metrics<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
) -> CommandResult<MetricHistory> {
    let port = port_file(&app);
    let waiting = archive_waiting(&app);
    let history = archive_job(app, move |data| {
        tauri::async_runtime::block_on(article_service().sync_one(
            data,
            port.as_deref(),
            &id,
            waiting,
        ))
    })
    .await?;
    ApiResponse::from_result(
        history
            .try_into()
            .map_err(|e| format!("互动已同步，{e}。请刷新历史核对，勿重复同步")),
    )
}

#[tauri::command]
pub async fn repair_media<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
    progress: Channel<RepairProgressDto>,
) -> CommandResult<MediaRepairDto> {
    let port = port_file(&app);
    let waiting = archive_waiting(&app);
    ApiResponse::from_result(
        archive_job(app, move |data| {
            let invalid = Cell::new(None);
            let result = tauri::async_runtime::block_on(article_service().repair_media(
                data,
                port.as_deref(),
                &id,
                |event| {
                    send_projected(&progress, event, &invalid);
                },
                waiting,
            ))?;
            finish_projected_job(result.try_into(), invalid)
        })
        .await,
    )
}

#[tauri::command]
pub fn stop_author() -> CommandResult<()> {
    article_service().stop_author();
    Ok(ApiResponse::success(()))
}

#[tauri::command]
pub async fn collect_content<R: tauri::Runtime>(
    app: AppHandle<R>,
    request: CollectRequest,
    progress: Channel<CollectionProgress>,
) -> CommandResult<CollectResult> {
    let port = port_file(&app);
    ApiResponse::from_result(
        background(app.clone(), move |data| {
            let batch = app.state::<archive::Batch>();
            let source = app
                .try_state::<collection::CollectionSource>()
                .map(|source| source.inner().clone())
                .unwrap_or_default();
            let invalid = Cell::new(None);
            let result = tauri::async_runtime::block_on(collection::run(
                data,
                port.as_deref(),
                &batch,
                collection::Job::Manual(request.into(), source),
                |p| send_projected(&progress, p, &invalid),
            ))?
            .ok_or("未返回手动采集结果")?;
            finish_projected_job(result.try_into(), invalid)
        })
        .await,
    )
}

#[cfg(test)]
pub(crate) struct ImportFolderSelection(pub Option<PathBuf>);

fn pick_import_folder<R: tauri::Runtime>(
    window: &tauri::WebviewWindow<R>,
) -> Option<tauri_plugin_dialog::FilePath> {
    #[cfg(test)]
    if let Some(selection) = window.try_state::<ImportFolderSelection>() {
        return selection.0.clone().map(tauri_plugin_dialog::FilePath::Path);
    }
    window
        .dialog()
        .file()
        .set_parent(window)
        .set_title("选择 X 归档目录（采集数据 / X）")
        .blocking_pick_folder()
}

#[tauri::command]
pub async fn import_archive<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
    progress: Channel<ImportProgress>,
) -> CommandResult<Option<ImportReport>> {
    ApiResponse::from_result(
        archive_job(window.app_handle().clone(), move |data| {
            let Some(folder) = pick_import_folder(&window) else {
                return Ok(None);
            };
            let invalid = Cell::new(None);
            let report = article_service().run(data, &folder.into_path()?, |p| {
                send_projected(&progress, p, &invalid);
            })?;
            finish_projected_job(report.try_into().map(Some), invalid)
        })
        .await,
    )
}

#[tauri::command]
pub async fn list_articles<R: tauri::Runtime>(app: AppHandle<R>) -> CommandResult<Vec<ArticleRow>> {
    ApiResponse::from_result(
        background(app, |data| article_service().list(data))
            .await?
            .into_iter()
            .map(|row| ArticleRow::try_from(row).map_err(String::from))
            .collect::<Result<_, _>>(),
    )
}

#[tauri::command]
pub async fn list_x_replies<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
) -> CommandResult<ReplyListDto> {
    let list = background(app, move |data| {
        social_service::services::replies::list(data, &id)
    })
    .await?;
    ApiResponse::from_result(ReplyListDto::try_from(list).map_err(String::from))
}

#[tauri::command]
pub async fn list_short_posts<R: tauri::Runtime>(
    app: AppHandle<R>,
) -> CommandResult<Vec<ShortPostDto>> {
    ApiResponse::from_result(
        background(app, |data| short_post_service().list_posts(data))
            .await?
            .into_iter()
            .map(|post| ShortPostDto::try_from(post).map_err(String::from))
            .collect::<Result<_, _>>(),
    )
}

#[tauri::command]
pub async fn set_short_post_favorite<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
    enabled: bool,
) -> CommandResult<()> {
    ApiResponse::from_result(
        background(app, move |data| {
            short_post_service().set_favorite(data, &id, enabled)
        })
        .await,
    )
}

#[tauri::command]
pub async fn get_short_post_media<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
    depth: u32,
    position: u32,
    preview: bool,
) -> Result<Response, String> {
    let data = app.state::<DataRoot>().0.clone();
    short_post_service()
        .read_media(data, id, depth, position, preview)
        .await
        .map(Response::new)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn preview_bilibili_profile<R: tauri::Runtime>(
    app: AppHandle<R>,
    url: String,
) -> CommandResult<BilibiliProfileDto> {
    let profile = background(app, move |data| {
        tauri::async_runtime::block_on(account::preview_bilibili_profile(data, &url))
    })
    .await?;
    Ok(ApiResponse::success(profile.into()))
}

#[tauri::command]
pub async fn refresh_bilibili_profile<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: JsInteger,
) -> CommandResult<()> {
    ApiResponse::from_result(
        background(app, move |data| {
            tauri::async_runtime::block_on(account::refresh_bilibili_profile(data, id.get()))
        })
        .await,
    )
}

#[tauri::command]
pub async fn bilibili_avatars<R: tauri::Runtime>(
    app: AppHandle<R>,
) -> CommandResult<std::collections::BTreeMap<String, String>> {
    ApiResponse::from_result(background(app, account::bilibili_avatars).await)
}

#[tauri::command]
pub async fn bilibili_history<R: tauri::Runtime>(
    app: AppHandle<R>,
) -> CommandResult<Vec<BilibiliTaskDto>> {
    let tasks = background(app, bilibili::history).await?;
    Ok(ApiResponse::success(
        tasks
            .into_iter()
            .map(BilibiliTaskDto::try_from)
            .collect::<Result<_, _>>()?,
    ))
}

#[tauri::command]
pub async fn bilibili_details<R: tauri::Runtime>(
    app: AppHandle<R>,
    task_id: JsInteger,
) -> CommandResult<BilibiliTaskDetailsDto> {
    let details = background(app, move |data| {
        Ok((
            bilibili::details(data, task_id.get())?,
            bilibili::run_state(data, task_id.get()),
        ))
    })
    .await?;
    Ok(ApiResponse::success(details.try_into()?))
}

#[tauri::command]
pub async fn bilibili_run_state<R: tauri::Runtime>(
    app: AppHandle<R>,
    task_id: Option<JsInteger>,
) -> CommandResult<Option<BilibiliRunStateDto>> {
    let run = background(app, move |data| {
        Ok(bilibili::current_run_state(
            data,
            task_id.map(JsInteger::get),
        ))
    })
    .await?;
    Ok(ApiResponse::success(
        run.map(BilibiliRunStateDto::try_from).transpose()?,
    ))
}

#[tauri::command]
pub fn control_bilibili_run(
    data: tauri::State<'_, DataRoot>,
    batch: tauri::State<'_, archive::Batch>,
    task_id: JsInteger,
    action: batch::Control,
) -> CommandResult<()> {
    bilibili::control(&data.0, task_id.get(), action).map_err(|e| e.to_string())?;
    batch.bilibili_changed(None);
    Ok(ApiResponse::success(()))
}

#[tauri::command]
pub async fn list_bilibili_videos<R: tauri::Runtime>(
    app: AppHandle<R>,
    query: BilibiliVideoQuery,
) -> CommandResult<Vec<BilibiliVideoDto>> {
    let query = query.try_into()?;
    let videos = background(app, move |data| bilibili::list_cards(data, &query)).await?;
    Ok(ApiResponse::success(
        videos
            .into_iter()
            .map(BilibiliVideoDto::try_from)
            .collect::<Result<_, _>>()?,
    ))
}

#[tauri::command]
pub async fn bilibili_channels<R: tauri::Runtime>(
    app: AppHandle<R>,
) -> CommandResult<Vec<BilibiliChannelDto>> {
    Ok(ApiResponse::success(
        background(app, bilibili::channels)
            .await?
            .into_iter()
            .map(Into::into)
            .collect(),
    ))
}

#[tauri::command]
pub async fn bilibili_channel_id<R: tauri::Runtime>(
    app: AppHandle<R>,
    account_id: JsInteger,
) -> CommandResult<Option<String>> {
    ApiResponse::from_result(
        background(app, move |data| {
            bilibili::followed_channel_id(data, account_id.get())
        })
        .await,
    )
}

#[tauri::command]
pub async fn get_bilibili_video<R: tauri::Runtime>(
    app: AppHandle<R>,
    bvid: String,
) -> CommandResult<BilibiliVideoDetailDto> {
    let detail = background(app, move |data| bilibili::video_detail(data, &bvid)).await?;
    Ok(ApiResponse::success(detail.try_into()?))
}

#[tauri::command]
pub async fn get_bilibili_cover<R: tauri::Runtime>(
    app: AppHandle<R>,
    bvid: String,
) -> Result<Response, String> {
    background(app, move |data| {
        Ok(Response::new(
            bilibili::cover(data, &bvid)?.unwrap_or_default(),
        ))
    })
    .await
}

#[tauri::command]
pub async fn set_bilibili_favorite<R: tauri::Runtime>(
    app: AppHandle<R>,
    bvid: String,
    enabled: bool,
) -> CommandResult<()> {
    ApiResponse::from_result(
        background(app, move |data| {
            bilibili::set_favorite(data, &bvid, enabled)
        })
        .await,
    )
}

#[tauri::command]
pub async fn bilibili_favorite_count<R: tauri::Runtime>(app: AppHandle<R>) -> CommandResult<u32> {
    ApiResponse::from_result(background(app, bilibili::favorite_count).await)
}

#[tauri::command]
pub async fn open_bilibili_source<R: tauri::Runtime>(
    app: AppHandle<R>,
    bvid: String,
    part: Option<u32>,
) -> CommandResult<()> {
    ApiResponse::from_result(
        background(app, move |data| bilibili::open_source(data, &bvid, part)).await,
    )
}

#[tauri::command]
pub async fn open_bilibili_channel<R: tauri::Runtime>(
    app: AppHandle<R>,
    channel_id: String,
) -> CommandResult<()> {
    ApiResponse::from_result(background(app, move |_| bilibili::open_channel(&channel_id)).await)
}

#[tauri::command]
pub async fn bilibili_metric_history<R: tauri::Runtime>(
    app: AppHandle<R>,
    bvid: String,
) -> CommandResult<BilibiliMetricHistoryDto> {
    let history = background(app, move |data| bilibili::metric_history(data, &bvid)).await?;
    Ok(ApiResponse::success(history.try_into()?))
}

#[tauri::command]
pub async fn sync_bilibili_metrics<R: tauri::Runtime>(
    app: AppHandle<R>,
    bvid: String,
) -> CommandResult<BilibiliMetricHistoryDto> {
    let source = app.clone();
    let history = background(app, move |data| {
        let changed = || source.state::<archive::Batch>().bilibili_changed(None);
        let result = tauri::async_runtime::block_on(bilibili::sync_metrics(data, &bvid, &changed));
        changed();
        result
    })
    .await?;
    ApiResponse::from_result(
        history
            .try_into()
            .map_err(|e| format!("互动已同步，{e}。请刷新历史核对，勿重复同步")),
    )
}

#[tauri::command]
pub async fn list_youtube_videos<R: tauri::Runtime>(
    app: AppHandle<R>,
    query: YoutubeVideoQuery,
) -> CommandResult<Vec<YoutubeVideoDto>> {
    let query = query.try_into()?;
    let videos = background(app, move |data| youtube::list_cards(data, &query)).await?;
    Ok(ApiResponse::success(
        videos
            .into_iter()
            .map(YoutubeVideoDto::try_from)
            .collect::<Result<_, _>>()?,
    ))
}

#[tauri::command]
pub async fn youtube_channel_id<R: tauri::Runtime>(
    app: AppHandle<R>,
    account_id: JsInteger,
) -> CommandResult<Option<String>> {
    ApiResponse::from_result(
        background(app, move |data| {
            youtube::followed_channel_id(data, account_id.get())
        })
        .await,
    )
}

#[tauri::command]
pub async fn get_youtube_video<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
) -> CommandResult<YoutubeVideoDetailDto> {
    let video = background(app, move |data| youtube::detail(data, &id)).await?;
    Ok(ApiResponse::success(video.try_into()?))
}

#[tauri::command]
pub async fn get_youtube_cover<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
) -> Result<Response, String> {
    background(app, move |data| {
        Ok(Response::new(
            youtube::cover(data, &id)?.unwrap_or_default(),
        ))
    })
    .await
}

#[tauri::command]
pub async fn set_youtube_favorite<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
    enabled: bool,
) -> CommandResult<()> {
    ApiResponse::from_result(
        background(app, move |data| youtube::set_favorite(data, &id, enabled)).await,
    )
}

#[tauri::command]
pub async fn youtube_favorite_count<R: tauri::Runtime>(app: AppHandle<R>) -> CommandResult<u32> {
    ApiResponse::from_result(background(app, youtube::favorite_count).await)
}

#[tauri::command]
pub async fn open_youtube_channel<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
) -> CommandResult<()> {
    ApiResponse::from_result(background(app, move |data| youtube::open_channel(data, &id)).await)
}

#[tauri::command]
pub async fn open_youtube_source<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
) -> CommandResult<()> {
    ApiResponse::from_result(background(app, move |data| youtube::open_source(data, &id)).await)
}

#[tauri::command]
pub async fn youtube_metric_history<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
) -> CommandResult<YoutubeMetricHistoryDto> {
    let history = background(app, move |data| youtube::metric_history(data, &id)).await?;
    Ok(ApiResponse::success(history.try_into()?))
}

#[tauri::command]
pub async fn sync_youtube_metrics<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
) -> CommandResult<YoutubeMetricHistoryDto> {
    let source = app.clone();
    let history = background(app, move |data| {
        let changed = || source.state::<archive::Batch>().youtube_changed(None);
        let result = tauri::async_runtime::block_on(youtube::sync_metrics(data, &id, &changed));
        changed();
        result
    })
    .await?;
    ApiResponse::from_result(
        history
            .try_into()
            .map_err(|e| format!("互动已同步，{e}。请刷新历史核对，勿重复同步")),
    )
}

#[tauri::command]
pub async fn search_articles<R: tauri::Runtime>(
    app: AppHandle<R>,
    query: String,
) -> CommandResult<Vec<SearchHitDto>> {
    ApiResponse::from_result(
        background(app, move |data| article_service().search(data, &query))
            .await?
            .into_iter()
            .map(|hit| SearchHitDto::try_from(hit).map_err(String::from))
            .collect::<Result<_, _>>(),
    )
}

#[tauri::command]
pub async fn set_favorite<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
    enabled: bool,
) -> CommandResult<()> {
    ApiResponse::from_result(
        background(app, move |data| {
            article_service().set_favorite(data, &id, enabled)
        })
        .await,
    )
}

#[tauri::command]
pub async fn open_source<R: tauri::Runtime>(app: AppHandle<R>, id: String) -> CommandResult<()> {
    ApiResponse::from_result(
        background(app, move |data| article_service().open_source(data, &id)).await,
    )
}

#[tauri::command]
pub async fn get_article<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
) -> CommandResult<ArticleDto> {
    ApiResponse::from_result(
        background(app, move |data| article_service().detail(data, &id))
            .await?
            .try_into()
            .map_err(String::from),
    )
}

#[tauri::command]
pub async fn get_cover<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
) -> Result<Response, String> {
    background(app, move |data| {
        Ok(Response::new(
            article_service().cover(data, &id)?.unwrap_or_default(),
        ))
    })
    .await
}

#[tauri::command]
pub async fn get_media<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
    position: JsInteger,
) -> Result<Response, String> {
    background(app, move |data| {
        Ok(Response::new(article_service().media(
            data,
            &id,
            position.get(),
        )?))
    })
    .await
}

#[tauri::command]
pub async fn article_versions<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
) -> CommandResult<Vec<ArticleVersionDto>> {
    ApiResponse::from_result(
        background(app, move |data| article_service().versions(data, &id))
            .await?
            .into_iter()
            .map(|version| ArticleVersionDto::try_from(version).map_err(String::from))
            .collect::<Result<_, _>>(),
    )
}

#[tauri::command]
pub async fn get_article_version<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
    version_id: JsInteger,
) -> CommandResult<ArticleDto> {
    ApiResponse::from_result(
        background(app, move |data| {
            article_service().version_detail(data, &id, version_id.get())
        })
        .await?
        .try_into()
        .map_err(String::from),
    )
}

#[tauri::command]
pub async fn get_version_cover<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
    version_id: JsInteger,
) -> Result<Response, String> {
    background(app, move |data| {
        Ok(Response::new(
            article_service()
                .version_cover(data, &id, version_id.get())?
                .unwrap_or_default(),
        ))
    })
    .await
}

#[tauri::command]
pub async fn get_version_media<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
    version_id: JsInteger,
    position: JsInteger,
) -> Result<Response, String> {
    background(app, move |data| {
        Ok(Response::new(article_service().version_media(
            data,
            &id,
            version_id.get(),
            position.get(),
        )?))
    })
    .await
}

#[tauri::command]
pub async fn start_article_video<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
    version_id: Option<JsInteger>,
    position: JsInteger,
) -> CommandResult<ArticleVideoPlaybackDto> {
    let Some(server) = app.try_state::<ArticleVideoServer>() else {
        return Err(ApiResponse::error(500, "本地视频播放服务不可用"));
    };
    let data = app.state::<DataRoot>().0.clone();
    ApiResponse::from_result(
        article_service()
            .start(
                server.playback(),
                data,
                id,
                version_id.map(JsInteger::get),
                position.get(),
            )
            .await
            .map(|playback_id| ArticleVideoPlaybackDto {
                url: server.url(&playback_id),
                playback_id,
            })
            .map_err(|error| error.to_string()),
    )
}

#[tauri::command]
pub async fn stop_article_video<R: tauri::Runtime>(
    app: AppHandle<R>,
    playback_id: String,
) -> CommandResult<()> {
    if let Some(server) = app.try_state::<ArticleVideoServer>() {
        article_service().stop(server.playback(), &playback_id);
    }
    Ok(ApiResponse::success(()))
}

#[tauri::command]
pub async fn get_article_video_poster<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
    version_id: Option<JsInteger>,
    position: JsInteger,
) -> Result<Response, String> {
    background(app, move |data| {
        article_service()
            .video_poster(data, &id, version_id.map(JsInteger::get), position.get())
            .map(Response::new)
    })
    .await
}

#[tauri::command]
pub async fn open_article_video<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
    version_id: Option<JsInteger>,
    position: JsInteger,
) -> CommandResult<()> {
    ApiResponse::from_result(
        background(app, move |data| {
            article_service().open_video(data, &id, version_id.map(JsInteger::get), position.get())
        })
        .await,
    )
}

#[tauri::command]
pub async fn resync_article<R: tauri::Runtime>(
    app: AppHandle<R>,
    id: String,
) -> CommandResult<ResyncResultDto> {
    let port = port_file(&app);
    let waiting = archive_waiting(&app);
    let result = archive_job(app, move |data| {
        tauri::async_runtime::block_on(article_service().resync_article(
            data,
            port.as_deref(),
            &id,
            waiting,
        ))
    })
    .await?;
    ApiResponse::from_result(
        result
            .try_into()
            .map_err(|e| format!("重新同步已保存，{e}。请刷新文章核对，勿重复同步")),
    )
}

pub(crate) fn port_file(app: &AppHandle<impl tauri::Runtime>) -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    let dir = app
        .path()
        .local_data_dir()
        .ok()?
        .join("Google/Chrome/User Data");
    #[cfg(target_os = "macos")]
    let dir = app.path().config_dir().ok()?.join("Google/Chrome");
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let dir = app.path().config_dir().ok()?.join("google-chrome");
    Some(dir.join("DevToolsActivePort"))
}

#[tauri::command]
pub async fn test_browser<R: tauri::Runtime>(
    app: AppHandle<R>,
    settings: Settings,
) -> CommandResult<String> {
    ApiResponse::from_result(browser::test(settings, port_file(&app).as_deref()).await)
}
