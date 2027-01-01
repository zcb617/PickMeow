#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
#[cfg(target_os = "linux")]
mod linux_single_instance;

use social_dao::db;
use social_model::models;
use social_model::models::runtime::{Runtime, RuntimeConfig};
use social_service::services;
use social_service::services::archive::{article_service, ArticleService};
use social_service::services::short_post::{short_post_service, ShortPostService};

use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tauri::Manager;

#[derive(Default)]
struct TrayAvailability(Arc<AtomicBool>);

fn should_hide_on_close(close_to_tray: bool, tray_available: bool) -> bool {
    close_to_tray && tray_available
}

fn initial_close_preference(data: &Path) -> bool {
    match services::window::load(data) {
        Ok(settings) => settings.close_to_tray,
        Err(error) => {
            eprintln!("[窗口] {error}，关闭主窗口时将直接退出");
            false
        }
    }
}

fn article_video_project<E>(
    runtime: Runtime,
    workspace: &Path,
    resource_dir: impl FnOnce() -> Result<PathBuf, E>,
) -> Result<Option<PathBuf>, E> {
    match runtime {
        Runtime::Dev => Ok(Some(
            workspace.join("vendor/youtube-video-download-help-skill"),
        )),
        Runtime::Test => Ok(None),
        Runtime::Release => Ok(Some(resource_dir()?.join("video-download"))),
    }
}

fn dev_data_dir(root: &Path) -> PathBuf {
    root.join("desktop/.local/data")
}

// Development/debug builds always isolate into `<workspace>/desktop/.local/data`
// so neither the primary checkout nor linked worktrees touch the release daily-use database.
fn data_root(
    root: &Path,
    default: PathBuf,
    dev: bool,
) -> std::io::Result<(PathBuf, Option<String>)> {
    if !dev {
        return Ok((default, None));
    }
    let data = dev_data_dir(root);
    validate_worktree(&data, &default)?;
    // A submodule checkout also has a .git file. Only a linked worktree
    // points back to a shared Git directory through commondir.
    let linked = std::fs::read_to_string(root.join(".git")).is_ok_and(|git| {
        git.trim_end()
            .strip_prefix("gitdir: ")
            .is_some_and(|dir| root.join(dir).join("commondir").is_file())
    });
    let label = if !linked {
        "主工作区".into()
    } else {
        let name = root.file_name().unwrap_or_default().to_string_lossy();
        format!("worktree: {name}")
    };
    Ok((data, Some(label)))
}

// Check before startup recovery opens SQLite, even when the Git hook was bypassed.
fn validate_worktree(data: &Path, daily: &Path) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    let unsafe_path = |path: &Path| Error::other(format!("开发数据路径未隔离：{}", path.display()));
    for path in data.ancestors().take(4) {
        match path.symlink_metadata() {
            Ok(meta) if !meta.is_dir() => return Err(unsafe_path(path)),
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            _ => (),
        }
    }
    if data.with_file_name("worktree-db.lock").try_exists()? {
        return Err(Error::other(
            "工作区数据正在初始化或上次初始化未完成，请检查 desktop/.local/worktree-db.lock",
        ));
    }
    if data.starts_with(daily)
        || daily.starts_with(data)
        || (data.try_exists()? && daily.try_exists()? && same_file::is_same_file(data, daily)?)
    {
        return Err(unsafe_path(data));
    }
    for name in [
        "library.sqlite",
        "library.sqlite-wal",
        "library.sqlite-shm",
        "library.sqlite-journal",
        "library.lock",
        "browser.json",
        "schedule.json",
        "window.json",
        "sync.json",
        "updates.json",
    ] {
        let path = data.join(name);
        let meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if !meta.is_file() {
            return Err(unsafe_path(&path));
        }
        #[cfg(unix)]
        if std::os::unix::fs::MetadataExt::nlink(&meta) != 1 {
            return Err(unsafe_path(&path));
        }
        #[cfg(not(unix))]
        if daily.join(name).try_exists()? && same_file::is_same_file(&path, daily.join(name))? {
            return Err(unsafe_path(&path));
        }
    }
    Ok(())
}

// A command is listed once. Only the migrated group participates in type export.
macro_rules! ipc_registry {
    (typed: [$($typed:ident $(::<$runtime:ty>)?),+ $(,)?], legacy: [$($legacy:ident),* $(,)?]) => {
        fn ipc_handler() -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
            tauri::generate_handler![$(commands::$typed,)+ $(commands::$legacy),*]
        }

        #[cfg(test)]
        #[test]
        fn ipc_export() {
            let builder = tauri_specta::Builder::<tauri::Wry>::new()
                .commands(tauri_specta::collect_commands![$(commands::$typed $(::<$runtime>)?),+]);
            ipc_tests::export(builder, &[$(stringify!($typed)),+], &[$(stringify!($legacy)),*]);
        }

        #[cfg(test)]
        fn mock_ipc() -> tauri::Builder<tauri::test::MockRuntime> {
            tauri::test::mock_builder().manage(commands::PendingCookies::default()).invoke_handler(tauri::generate_handler![$(commands::$typed),+])
        }
    };
}

#[cfg(test)]
mod ipc_tests;

ipc_registry! {
    typed: [
        about_info,
        update_status,
        configure_updates,
        run_update::<tauri::Wry>,
        open_project_home,
        window_settings,
        update_window_settings,
        sync_settings,
        update_sync_settings,
        startup_settings::<tauri::Wry>,
        update_startup_settings::<tauri::Wry>,
        api_service_state,
        save_api_service_settings,
        harness_status::<tauri::Wry>,
        sync_harness::<tauri::Wry>,
        sync_all_harnesses::<tauri::Wry>,
        remove_harness::<tauri::Wry>,
        metric_history::<tauri::Wry>,
        sync_metrics::<tauri::Wry>,
        batch_history::<tauri::Wry>,
        short_post_history::<tauri::Wry>,
        short_post_details::<tauri::Wry>,
        short_post_screenshot::<tauri::Wry>,
        youtube_history::<tauri::Wry>,
        youtube_details::<tauri::Wry>,
        control_youtube,
        batch_details::<tauri::Wry>,
        batch_screenshot::<tauri::Wry>,
        watch_batch::<tauri::Wry>,
        browser_settings::<tauri::Wry>,
        collection_settings::<tauri::Wry>,
        select_youtube_cookies::<tauri::Wry>,
        select_bilibili_cookies::<tauri::Wry>,
        test_browser::<tauri::Wry>,
        collect_content::<tauri::Wry>,
        repair_media::<tauri::Wry>,
        repair_batch_media::<tauri::Wry>,
        collection_accounts::<tauri::Wry>,
        list_follows::<tauri::Wry>,
        parse_profile,
        follow::<tauri::Wry>,
        refresh_youtube_profile::<tauri::Wry>,
        youtube_avatars::<tauri::Wry>,
        edit_follow::<tauri::Wry>,
        unfollow::<tauri::Wry>,
        set_collection_enabled::<tauri::Wry>,
        open_profile::<tauri::Wry>,
        save_collection_settings::<tauri::Wry>,
        collect_batch::<tauri::Wry>,
        control_batch,
        stop_author,
        import_archive::<tauri::Wry>,
        list_articles::<tauri::Wry>,
        list_short_posts::<tauri::Wry>,
        list_x_replies::<tauri::Wry>,
        set_short_post_favorite::<tauri::Wry>,
        get_short_post_media::<tauri::Wry>,
        preview_bilibili_profile::<tauri::Wry>,
        refresh_bilibili_profile::<tauri::Wry>,
        bilibili_avatars::<tauri::Wry>,
        bilibili_history::<tauri::Wry>,
        bilibili_details::<tauri::Wry>,
        bilibili_run_state::<tauri::Wry>,
        control_bilibili_run,
        list_bilibili_videos::<tauri::Wry>,
        bilibili_channels::<tauri::Wry>,
        bilibili_channel_id::<tauri::Wry>,
        get_bilibili_video::<tauri::Wry>,
        get_bilibili_cover::<tauri::Wry>,
        set_bilibili_favorite::<tauri::Wry>,
        bilibili_favorite_count::<tauri::Wry>,
        open_bilibili_source::<tauri::Wry>,
        open_bilibili_channel::<tauri::Wry>,
        bilibili_metric_history::<tauri::Wry>,
        sync_bilibili_metrics::<tauri::Wry>,
        list_youtube_videos::<tauri::Wry>,
        youtube_channel_id::<tauri::Wry>,
        get_youtube_video::<tauri::Wry>,
        get_youtube_cover::<tauri::Wry>,
        set_youtube_favorite::<tauri::Wry>,
        youtube_favorite_count::<tauri::Wry>,
        open_youtube_channel::<tauri::Wry>,
        open_youtube_source::<tauri::Wry>,
        youtube_metric_history::<tauri::Wry>,
        sync_youtube_metrics::<tauri::Wry>,
        search_articles::<tauri::Wry>,
        set_favorite::<tauri::Wry>,
        open_source::<tauri::Wry>,
        get_article::<tauri::Wry>,
        get_cover::<tauri::Wry>,
        get_media::<tauri::Wry>,
        article_versions::<tauri::Wry>,
        get_article_version::<tauri::Wry>,
        get_version_cover::<tauri::Wry>,
        get_version_media::<tauri::Wry>,
        start_article_video::<tauri::Wry>,
        stop_article_video::<tauri::Wry>,
        get_article_video_poster::<tauri::Wry>,
        open_article_video::<tauri::Wry>,
        resync_article::<tauri::Wry>,
    ],
    legacy: []
}

#[cfg(target_os = "linux")]
const SNI_PATH: &str = "/StatusNotifierItem";
#[cfg(target_os = "linux")]
const MENU_PATH: &str = "/MenuBar";
#[cfg(target_os = "linux")]
const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
#[cfg(target_os = "linux")]
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
#[cfg(target_os = "linux")]
const WATCHER_IFACE: &str = "org.kde.StatusNotifierWatcher";
#[cfg(target_os = "linux")]
const MENU_ITEM_SHOW_ID: i32 = 1;
#[cfg(target_os = "linux")]
const MENU_ITEM_QUIT_ID: i32 = 2;
#[cfg(target_os = "linux")]
const MENU_ITEM_SHOW_LABEL: &str = "显示拾喵";
#[cfg(target_os = "linux")]
const GDK_CURRENT_TIME: u32 = 0;

#[cfg(target_os = "linux")]
const SNI_XML: &str = r#"
<node>
  <interface name="org.kde.StatusNotifierItem">
    <property name="Category" type="s" access="read"/>
    <property name="Id" type="s" access="read"/>
    <property name="Title" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="WindowId" type="i" access="read"/>
    <property name="IconThemePath" type="s" access="read"/>
    <property name="Menu" type="o" access="read"/>
    <property name="ItemIsMenu" type="b" access="read"/>
    <property name="IconName" type="s" access="read"/>
    <property name="IconPixmap" type="a(iiay)" access="read"/>
    <property name="OverlayIconName" type="s" access="read"/>
    <property name="OverlayIconPixmap" type="a(iiay)" access="read"/>
    <property name="AttentionIconName" type="s" access="read"/>
    <property name="AttentionIconPixmap" type="a(iiay)" access="read"/>
    <property name="AttentionMovieName" type="s" access="read"/>
    <method name="ContextMenu">
      <arg name="x" type="i" direction="in"/>
      <arg name="y" type="i" direction="in"/>
    </method>
    <method name="Activate">
      <arg name="x" type="i" direction="in"/>
      <arg name="y" type="i" direction="in"/>
    </method>
    <method name="ProvideXdgActivationToken">
      <arg name="token" type="s" direction="in"/>
    </method>
    <method name="SecondaryActivate">
      <arg name="x" type="i" direction="in"/>
      <arg name="y" type="i" direction="in"/>
    </method>
    <method name="XAyatanaSecondaryActivate">
      <arg name="timestamp" type="u" direction="in"/>
    </method>
    <method name="Scroll">
      <arg name="delta" type="i" direction="in"/>
      <arg name="orientation" type="s" direction="in"/>
    </method>
  </interface>
</node>
"#;

#[cfg(target_os = "linux")]
const DBUSMENU_XML: &str = r#"
<node>
  <interface name="com.canonical.dbusmenu">
    <property name="Version" type="u" access="read"/>
    <property name="TextDirection" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="IconThemePath" type="as" access="read"/>
    <method name="GetLayout">
      <arg name="parentId" type="i" direction="in"/>
      <arg name="recursionDepth" type="i" direction="in"/>
      <arg name="propertyNames" type="as" direction="in"/>
      <arg name="revision" type="u" direction="out"/>
      <arg name="layout" type="(ia{sv}av)" direction="out"/>
    </method>
    <method name="GetGroupProperties">
      <arg name="ids" type="ai" direction="in"/>
      <arg name="propertyNames" type="as" direction="in"/>
      <arg name="properties" type="a(ia{sv})" direction="out"/>
    </method>
    <method name="GetProperty">
      <arg name="id" type="i" direction="in"/>
      <arg name="name" type="s" direction="in"/>
      <arg name="value" type="v" direction="out"/>
    </method>
    <method name="Event">
      <arg name="id" type="i" direction="in"/>
      <arg name="eventId" type="s" direction="in"/>
      <arg name="data" type="v" direction="in"/>
      <arg name="timestamp" type="u" direction="in"/>
    </method>
    <method name="EventGroup">
      <arg name="events" type="a(isvu)" direction="in"/>
      <arg name="idErrors" type="ai" direction="out"/>
    </method>
    <method name="AboutToShow">
      <arg name="id" type="i" direction="in"/>
      <arg name="needUpdate" type="b" direction="out"/>
    </method>
    <method name="AboutToShowGroup">
      <arg name="ids" type="ai" direction="in"/>
      <arg name="updatesNeeded" type="ai" direction="out"/>
      <arg name="idErrors" type="ai" direction="out"/>
    </method>
  </interface>
</node>
"#;

#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DisplayBackend {
    Wayland,
    X11,
    Other,
}

// GTK 3.24 already links libgdk-3.so.0. Its Wayland backend consumes the
// display-level startup notification ID inside gdk_wayland_window_focus via
// xdg_activation_v1, whereas gdk_wayland_window_set_startup_id is a stub.
#[cfg(target_os = "linux")]
extern "C" {
    fn gdk_wayland_display_get_type() -> glib::ffi::GType;
    fn gdk_wayland_display_set_startup_notification_id(
        display: *mut std::ffi::c_void,
        startup_id: *const std::ffi::c_char,
    );
    fn gdk_x11_display_get_type() -> glib::ffi::GType;
    fn gdk_x11_display_set_startup_notification_id(
        display: *mut std::ffi::c_void,
        startup_id: *const std::ffi::c_char,
    );
}

#[cfg(target_os = "linux")]
#[derive(Default)]
struct ActivationSlot {
    pending: std::cell::RefCell<Option<String>>,
}

#[cfg(target_os = "linux")]
impl ActivationSlot {
    fn store(&self, token: String) -> Option<String> {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.pending.borrow_mut().replace(trimmed.to_owned())
    }

    fn take(&self) -> Option<String> {
        self.pending.borrow_mut().take()
    }
}

#[cfg(target_os = "linux")]
struct LinuxTrayState {
    _connection: gio::DBusConnection,
    _sni_reg: gio::RegistrationId,
    _menu_reg: gio::RegistrationId,
    _owner: gio::OwnerId,
}

#[cfg(target_os = "linux")]
fn rgba_to_argb_pixmap(rgba: &[u8], width: u32, height: u32, target: u32) -> (i32, i32, Vec<u8>) {
    let src_w = width.max(1) as usize;
    let src_h = height.max(1) as usize;
    let dst_w = target.min(width.max(1)) as usize;
    let dst_h = target.min(height.max(1)) as usize;
    let mut argb = Vec::with_capacity(dst_w * dst_h * 4);

    for y in 0..dst_h {
        let y0 = y * src_h / dst_h;
        let y1 = ((y + 1) * src_h / dst_h).max(y0 + 1).min(src_h);
        for x in 0..dst_w {
            let x0 = x * src_w / dst_w;
            let x1 = ((x + 1) * src_w / dst_w).max(x0 + 1).min(src_w);
            let mut sum_r = 0u64;
            let mut sum_g = 0u64;
            let mut sum_b = 0u64;
            let mut sum_a = 0u64;
            let mut count = 0u64;

            for sy in y0..y1 {
                for sx in x0..x1 {
                    let offset = (sy * src_w + sx) * 4;
                    if offset + 3 < rgba.len() {
                        let r = u64::from(rgba[offset]);
                        let g = u64::from(rgba[offset + 1]);
                        let b = u64::from(rgba[offset + 2]);
                        let a = u64::from(rgba[offset + 3]);
                        sum_r += r * a;
                        sum_g += g * a;
                        sum_b += b * a;
                        sum_a += a;
                        count += 1;
                    }
                }
            }

            let a = sum_a.checked_div(count).unwrap_or(0) as u8;
            let r = sum_r.checked_div(sum_a).unwrap_or(0) as u8;
            let g = sum_g.checked_div(sum_a).unwrap_or(0) as u8;
            let b = sum_b.checked_div(sum_a).unwrap_or(0) as u8;
            argb.push(a);
            argb.push(r);
            argb.push(g);
            argb.push(b);
        }
    }

    (dst_w as i32, dst_h as i32, argb)
}

#[cfg(target_os = "linux")]
fn build_icon_pixmaps(rgba: &[u8], width: u32, height: u32) -> glib::Variant {
    use glib::variant::ToVariant;

    let sizes = if width < 32 || height < 32 {
        vec![width.max(height).max(1)]
    } else {
        vec![32u32, 64u32]
    };
    let entries: Vec<glib::Variant> = sizes
        .into_iter()
        .map(|size| {
            let (w, h, bytes) = rgba_to_argb_pixmap(rgba, width, height, size);
            glib::Variant::tuple_from_iter([
                w.to_variant(),
                h.to_variant(),
                glib::Variant::array_from_fixed_array(&bytes),
            ])
        })
        .collect();
    glib::Variant::array_from_iter::<(i32, i32, Vec<u8>)>(entries)
}

#[cfg(target_os = "linux")]
fn empty_pixmaps() -> glib::Variant {
    glib::Variant::array_from_iter::<(i32, i32, Vec<u8>)>(std::iter::empty::<glib::Variant>())
}

#[cfg(target_os = "linux")]
fn menu_item_props(
    id: i32,
    filter: &[String],
) -> Option<std::collections::HashMap<&'static str, glib::Variant>> {
    use glib::variant::ToVariant;

    let mut props = match id {
        0 => std::collections::HashMap::from([("children-display", "submenu".to_variant())]),
        MENU_ITEM_SHOW_ID | MENU_ITEM_QUIT_ID => std::collections::HashMap::from([
            ("type", "standard".to_variant()),
            (
                "label",
                if id == MENU_ITEM_SHOW_ID {
                    MENU_ITEM_SHOW_LABEL
                } else {
                    "退出"
                }
                .to_variant(),
            ),
            ("enabled", true.to_variant()),
            ("visible", true.to_variant()),
        ]),
        _ => return None,
    };
    if !filter.is_empty() {
        props.retain(|key, _| filter.iter().any(|wanted| wanted == key));
    }
    Some(props)
}

#[cfg(target_os = "linux")]
fn props_variant(props: &std::collections::HashMap<&'static str, glib::Variant>) -> glib::Variant {
    use glib::variant::{DictEntry, ToVariant};

    let entries: Vec<DictEntry<&str, glib::Variant>> = props
        .iter()
        .map(|(key, value)| DictEntry::new(*key, value.clone()))
        .collect();
    glib::Variant::array_from_iter::<DictEntry<String, glib::Variant>>(
        entries.into_iter().map(|entry| entry.to_variant()),
    )
}

#[cfg(target_os = "linux")]
fn menu_layout(parent_id: i32, recursion_depth: i32, filter: &[String]) -> glib::Variant {
    use glib::variant::ToVariant;

    let props = menu_item_props(parent_id, filter).unwrap_or_default();
    let children: Vec<glib::Variant> = if parent_id == 0 && recursion_depth != 0 {
        let child_depth = if recursion_depth > 0 {
            recursion_depth - 1
        } else {
            -1
        };
        [MENU_ITEM_SHOW_ID, MENU_ITEM_QUIT_ID]
            .into_iter()
            .map(|id| menu_layout(id, child_depth, filter).to_variant())
            .collect()
    } else {
        Vec::new()
    };
    let children_variant = glib::Variant::array_from_iter::<glib::Variant>(children);
    glib::Variant::tuple_from_iter([
        parent_id.to_variant(),
        props_variant(&props),
        children_variant,
    ])
}

#[cfg(target_os = "linux")]
fn detect_display_backend(display: &gdk::Display) -> DisplayBackend {
    use glib::object::ObjectType;

    let ptr: *mut glib::gobject_ffi::GTypeInstance = display.as_ptr().cast();
    // SAFETY: `display` is a live GdkDisplay GObject instance, and both
    // `gdk_*_display_get_type` functions are public symbols in libgdk-3.
    unsafe {
        if glib::gobject_ffi::g_type_check_instance_is_a(ptr, gdk_wayland_display_get_type()) != 0 {
            DisplayBackend::Wayland
        } else if glib::gobject_ffi::g_type_check_instance_is_a(ptr, gdk_x11_display_get_type())
            != 0
        {
            DisplayBackend::X11
        } else {
            DisplayBackend::Other
        }
    }
}

#[cfg(target_os = "linux")]
fn apply_activation_token(
    display: &gdk::Display,
    gtk_window: &gtk::ApplicationWindow,
    token: Option<&str>,
) -> DisplayBackend {
    use glib::object::ObjectType;
    use gtk::prelude::GtkWindowExt;

    let backend = detect_display_backend(display);
    let Some(token) = token.filter(|value| !value.is_empty()) else {
        return backend;
    };
    let Ok(c_token) = std::ffi::CString::new(token) else {
        return backend;
    };
    let display_ptr: *mut std::ffi::c_void = display.as_ptr().cast();
    match backend {
        DisplayBackend::Wayland => {
            // SAFETY: `backend` verified `display` is a GdkWaylandDisplay.
            unsafe {
                gdk_wayland_display_set_startup_notification_id(display_ptr, c_token.as_ptr());
            }
        }
        DisplayBackend::X11 => {
            // SAFETY: `backend` verified `display` is a GdkX11Display.
            unsafe {
                gdk_x11_display_set_startup_notification_id(display_ptr, c_token.as_ptr());
            }
            gtk_window.set_startup_id(token);
        }
        DisplayBackend::Other => {
            gtk_window.set_startup_id(token);
        }
    }
    backend
}

#[cfg(target_os = "linux")]
fn notify_stale_x11_token(app: &tauri::AppHandle, stale_token: Option<String>) {
    use gtk::prelude::WidgetExt;

    let Some(token) = stale_token else {
        return;
    };
    if let Some(window) = app.get_webview_window("main") {
        if let Ok(gtk_window) = window.gtk_window() {
            let display = gtk_window.display();
            if matches!(detect_display_backend(&display), DisplayBackend::X11) {
                display.notify_startup_complete(&token);
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn present_main_window(
    app: &tauri::AppHandle,
    token: Option<&str>,
    timestamp: u32,
) -> Result<(), String> {
    use gtk::prelude::{GtkWindowExt, WidgetExt};

    let Some(window) = app.get_webview_window("main") else {
        return Err("找不到主窗口".into());
    };
    let Ok(gtk_window) = window.gtk_window() else {
        window.show().map_err(|error| error.to_string())?;
        let _ = window.unminimize();
        let _ = window.set_focus();
        return Ok(());
    };
    let event_time = if timestamp == 0 {
        GDK_CURRENT_TIME
    } else {
        timestamp
    };
    let display = gtk_window.display();
    let backend = apply_activation_token(&display, &gtk_window, token);
    gtk_window.show_all();
    gtk_window.deiconify();
    gtk_window.present_with_time(event_time);
    if matches!(backend, DisplayBackend::X11) {
        if let Some(token) = token.filter(|value| !value.is_empty()) {
            display.notify_startup_complete(token);
        }
    }
    Ok(())
}

// 注册是异步的。桌面托盘服务重启后，旧请求的回调不能覆盖新状态。
#[cfg(target_os = "linux")]
struct TrayRegistration {
    available: Arc<AtomicBool>,
    generation: std::cell::Cell<u64>,
}

#[cfg(target_os = "linux")]
impl TrayRegistration {
    fn invalidate(&self) -> u64 {
        self.available.store(false, Ordering::Release);
        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        generation
    }

    fn complete(&self, generation: u64, success: bool) {
        if generation == self.generation.get() {
            self.available.store(success, Ordering::Release);
        }
    }
}

#[cfg(target_os = "linux")]
fn register_with_watcher(
    connection: &gio::DBusConnection,
    bus_name: &str,
    registered: std::rc::Rc<TrayRegistration>,
) {
    use glib::variant::ToVariant;
    let generation = registered.invalidate();

    connection.call(
        Some(WATCHER_NAME),
        WATCHER_PATH,
        WATCHER_IFACE,
        "RegisterStatusNotifierItem",
        Some(&(bus_name,).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        5_000,
        gio::Cancellable::NONE,
        move |result| {
            registered.complete(generation, result.is_ok());
            if let Err(error) = result {
                eprintln!("[托盘] 注册 StatusNotifierItem 失败：{error}");
            }
        },
    );
}

#[cfg(target_os = "linux")]
fn setup_tray(
    app: &tauri::App,
    name: &str,
    minimized: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    use glib::variant::{ObjectPath, ToVariant};
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    let icon = app.default_window_icon().ok_or("缺少托盘图标")?;
    let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
    let sni_node = gio::DBusNodeInfo::for_xml(SNI_XML)?;
    let sni_iface = sni_node
        .lookup_interface("org.kde.StatusNotifierItem")
        .ok_or("缺少 StatusNotifierItem 接口定义")?;
    let menu_node = gio::DBusNodeInfo::for_xml(DBUSMENU_XML)?;
    let menu_iface = menu_node
        .lookup_interface("com.canonical.dbusmenu")
        .ok_or("缺少 DBusMenu 接口定义")?;

    let icon_pixmaps = build_icon_pixmaps(icon.rgba(), icon.width(), icon.height());
    let empty_icon_pixmaps = empty_pixmaps();
    let item_id = glib::prgname()
        .map(|value| value.to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "social-desktop".to_owned());
    let title = name.to_owned();
    let menu_path = ObjectPath::try_from(MENU_PATH)?.to_variant();
    let activation = Rc::new(ActivationSlot::default());

    let sni_app = app.handle().clone();
    let sni_activation = Rc::clone(&activation);
    let sni_reg = connection
        .register_object(SNI_PATH, &sni_iface)
        .method_call(
            move |_conn, _sender, _path, _iface, method, params, invocation| match method {
                "ProvideXdgActivationToken" => {
                    if let Some(token) = params.child_value(0).get::<String>() {
                        let stale = sni_activation.store(token);
                        notify_stale_x11_token(&sni_app, stale);
                    }
                    invocation.return_value(None);
                }
                "Activate" | "SecondaryActivate" => {
                    let token = sni_activation.take();
                    let _ = present_main_window(&sni_app, token.as_deref(), GDK_CURRENT_TIME);
                    invocation.return_value(None);
                }
                "XAyatanaSecondaryActivate" => {
                    let timestamp = params.child_value(0).get::<u32>().unwrap_or(0);
                    let token = sni_activation.take();
                    let _ = present_main_window(&sni_app, token.as_deref(), timestamp);
                    invocation.return_value(None);
                }
                "ContextMenu" | "Scroll" => {
                    invocation.return_value(None);
                }
                _ => {
                    invocation.return_error(
                        gio::DBusError::UnknownMethod,
                        &format!("未知方法：{method}"),
                    );
                }
            },
        )
        .property(
            move |_conn, _sender, _path, _iface, property| match property {
                "Category" => "ApplicationStatus".to_variant(),
                "Id" => item_id.to_variant(),
                "Title" => title.to_variant(),
                "Status" => "Active".to_variant(),
                "WindowId" => 0i32.to_variant(),
                "IconThemePath" | "IconName" | "OverlayIconName" | "AttentionIconName"
                | "AttentionMovieName" => "".to_variant(),
                "Menu" => menu_path.clone(),
                "ItemIsMenu" => false.to_variant(),
                "IconPixmap" => icon_pixmaps.clone(),
                "OverlayIconPixmap" | "AttentionIconPixmap" => empty_icon_pixmaps.clone(),
                _ => "".to_variant(),
            },
        )
        .build()?;

    let menu_app = app.handle().clone();
    let menu_activation = Rc::clone(&activation);
    let handle_event = move |item: &glib::Variant| {
        if item.child_value(1).str() != Some("clicked") {
            return;
        }
        match item.child_value(0).get::<i32>() {
            Some(MENU_ITEM_SHOW_ID) => {
                let timestamp = item.child_value(3).get::<u32>().unwrap_or(0);
                let token = menu_activation.take();
                let _ = present_main_window(&menu_app, token.as_deref(), timestamp);
            }
            Some(MENU_ITEM_QUIT_ID) => menu_app.exit(0),
            _ => (),
        }
    };
    let menu_reg = connection
        .register_object(MENU_PATH, &menu_iface)
        .method_call(
            move |_conn, _sender, _path, _iface, method, params, invocation| match method {
                "GetLayout" => {
                    let parent_id = params.child_value(0).get::<i32>().unwrap_or(0);
                    let depth = params.child_value(1).get::<i32>().unwrap_or(-1);
                    let filter = params
                        .child_value(2)
                        .get::<Vec<String>>()
                        .unwrap_or_default();
                    let layout = menu_layout(parent_id, depth, &filter);
                    let reply = glib::Variant::tuple_from_iter([1u32.to_variant(), layout]);
                    invocation.return_value(Some(&reply));
                }
                "GetGroupProperties" => {
                    let ids = params.child_value(0).get::<Vec<i32>>().unwrap_or_default();
                    let filter = params
                        .child_value(1)
                        .get::<Vec<String>>()
                        .unwrap_or_default();
                    let items: Vec<glib::Variant> = ids
                        .into_iter()
                        .filter_map(|id| {
                            let props = menu_item_props(id, &filter)?;
                            Some(glib::Variant::tuple_from_iter([
                                id.to_variant(),
                                props_variant(&props),
                            ]))
                        })
                        .collect();
                    let reply =
                        glib::Variant::tuple_from_iter([glib::Variant::array_from_iter::<(
                            i32,
                            HashMap<String, glib::Variant>,
                        )>(items)]);
                    invocation.return_value(Some(&reply));
                }
                "GetProperty" => {
                    let id = params.child_value(0).get::<i32>().unwrap_or(0);
                    let prop_name = params.child_value(1).get::<String>().unwrap_or_default();
                    if let Some(value) = menu_item_props(id, &[])
                        .and_then(|mut props| props.remove(prop_name.as_str()))
                    {
                        let reply = glib::Variant::tuple_from_iter([value.to_variant()]);
                        invocation.return_value(Some(&reply));
                    } else {
                        invocation.return_error(
                            gio::DBusError::InvalidArgs,
                            &format!("未知菜单属性：{id}.{prop_name}"),
                        );
                    }
                }
                "Event" => {
                    handle_event(&params);
                    invocation.return_value(None);
                }
                "EventGroup" => {
                    let events = params.child_value(0);
                    for index in 0..events.n_children() {
                        handle_event(&events.child_value(index));
                    }
                    let reply = (Vec::<i32>::new(),).to_variant();
                    invocation.return_value(Some(&reply));
                }
                "AboutToShow" => {
                    let reply = (false,).to_variant();
                    invocation.return_value(Some(&reply));
                }
                "AboutToShowGroup" => {
                    let reply = (Vec::<i32>::new(), Vec::<i32>::new()).to_variant();
                    invocation.return_value(Some(&reply));
                }
                _ => {
                    invocation.return_error(
                        gio::DBusError::UnknownMethod,
                        &format!("未知菜单方法：{method}"),
                    );
                }
            },
        )
        .property(
            move |_conn, _sender, _path, _iface, property| match property {
                "Version" => 3u32.to_variant(),
                "TextDirection" => "ltr".to_variant(),
                "Status" => "normal".to_variant(),
                "IconThemePath" => Vec::<String>::new().to_variant(),
                _ => "".to_variant(),
            },
        )
        .build()?;

    let unique_suffix: String = connection
        .unique_name()
        .map(|name| {
            name.chars()
                .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
                .collect()
        })
        .filter(|value: &String| !value.is_empty())
        .unwrap_or_else(|| "session".to_owned());
    let bus_name = format!("org.kde.StatusNotifierItem-{unique_suffix}-1");
    let watcher_started = Rc::new(RefCell::new(None::<gio::WatcherId>));
    let owner_watcher = Rc::clone(&watcher_started);
    let owner_bus_name = bus_name.clone();
    // 桌面托盘可能晚于应用启动；总线连接成功不代表桌面已接收图标。
    let registered = Rc::new(TrayRegistration {
        available: app.state::<TrayAvailability>().0.clone(),
        generation: Default::default(),
    });
    let owner_lost = Rc::clone(&registered);
    if minimized {
        let ready = Rc::clone(&registered);
        let handle = app.handle().clone();
        glib::timeout_add_local_once(std::time::Duration::from_secs(10), move || {
            if !ready.available.load(Ordering::Acquire) {
                eprintln!("[托盘] 桌面未确认托盘注册，改为显示主窗口");
                if let Some(window) = handle.get_webview_window("main") {
                    if let Err(error) = window.show() {
                        eprintln!("[托盘] 无法显示主窗口：{error}");
                    }
                }
            }
        });
    }
    let owner = gio::bus_own_name_on_connection(
        &connection,
        &bus_name,
        gio::BusNameOwnerFlags::NONE,
        move |conn, _name| {
            let mut slot = owner_watcher.borrow_mut();
            if slot.is_some() {
                register_with_watcher(&conn, &owner_bus_name, Rc::clone(&registered));
                return;
            }
            let reg_name = owner_bus_name.clone();
            let ready = Rc::clone(&registered);
            let vanished = Rc::clone(&registered);
            let watcher_id = gio::bus_watch_name_on_connection(
                &conn,
                WATCHER_NAME,
                gio::BusNameWatcherFlags::NONE,
                move |conn, _name, _owner| {
                    register_with_watcher(&conn, &reg_name, Rc::clone(&ready));
                },
                move |_conn, _name| {
                    vanished.invalidate();
                },
            );
            *slot = Some(watcher_id);
        },
        move |_conn, _name| {
            owner_lost.invalidate();
        },
    );

    app.manage(LinuxTrayState {
        _connection: connection,
        _sni_reg: sni_reg,
        _menu_reg: menu_reg,
        _owner: owner,
    });
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn setup_tray(
    app: &tauri::App,
    name: &str,
    _minimized: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::TrayIconBuilder;

    let icon = app.default_window_icon().ok_or("缺少托盘图标")?;
    let show = MenuItem::with_id(app, "show-main", "显示拾喵", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit-app", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;
    TrayIconBuilder::new()
        .icon(icon.clone())
        .tooltip(name)
        .menu(&menu)
        .on_menu_event(|app, event| {
            if event.id() == "quit-app" {
                app.exit(0);
            } else if event.id() == "show-main" {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.unminimize();
                    let _ = window.set_focus();
                }
            }
        })
        .build(app)?;
    app.state::<TrayAvailability>()
        .0
        .store(true, Ordering::Release);
    Ok(())
}

// Must match the per-checkout .desktop filename before GTK creates a Wayland window.
#[cfg(target_os = "linux")]
fn configure_linux_identity(name: &str) {
    if !RuntimeConfig::is_release() {
        let desktop = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let digest = glib::compute_checksum_for_data(
            glib::ChecksumType::Sha256,
            desktop.as_os_str().as_encoded_bytes(),
        )
        .expect("GLib supports SHA-256");
        let id = format!("social-desktop-dev-{}", &digest[..12]);
        glib::set_prgname(Some(id.as_str()));
    }
    glib::set_application_name(name);
}

#[derive(Debug, PartialEq, Eq)]
struct LaunchOptions {
    runtime: Runtime,
    minimized: bool,
}

fn parse_launch_options(args: impl Iterator<Item = String>) -> Result<LaunchOptions, &'static str> {
    let mut mode = None;
    let mut minimized = false;
    for arg in args {
        let runtime = match arg.as_str() {
            "--minimized" if minimized => return Err("不能重复指定 --minimized"),
            "--minimized" => {
                minimized = true;
                continue;
            }
            "--runtime=dev" => Runtime::Dev,
            "--runtime=test" => Runtime::Test,
            "--runtime=release" => Runtime::Release,
            _ => return Err("未知启动参数，仅支持 --runtime=dev|test|release 和 --minimized"),
        };
        if mode.replace(runtime).is_some() {
            return Err("不能重复指定运行环境");
        }
    }
    let runtime = mode.ok_or("请指定 --runtime=dev、--runtime=test 或 --runtime=release")?;
    Ok(LaunchOptions { runtime, minimized })
}

#[cfg(target_os = "linux")]
fn start_web(
    context: &mut tauri::Context<tauri::Wry>,
) -> Result<Option<services::web_server::WebServer>, Box<dyn std::error::Error>> {
    // Only development and E2E launchers can provide an existing Vite listener.
    let (mut url, server) = match (RuntimeConfig::get(), std::env::var("SOCIAL_DEV_URL")) {
        (Runtime::Dev | Runtime::Test, Ok(address)) => {
            let url = tauri::Url::parse(&address)?;
            if url.scheme() != "http"
                || url.host_str() != Some("127.0.0.1")
                || !matches!(url.port(), Some(1..))
                || !url.username().is_empty()
                || url.password().is_some()
            {
                return Err("开发界面必须使用动态本机地址".into());
            }
            (url, None)
        }
        _ => {
            let dir = tauri::utils::platform::resource_dir(
                context.package_info(),
                &tauri::Env::default(),
            )?;
            let (server, port) = services::web_server::start(&dir)?;
            (
                tauri::Url::parse(&format!("http://127.0.0.1:{port}/"))?,
                Some(server),
            )
        }
    };
    if !RuntimeConfig::is_release() {
        url.query_pairs_mut().append_pair(
            "runtime",
            if RuntimeConfig::is_test() {
                "test"
            } else {
                "dev"
            },
        );
    }
    eprintln!("[Vite] {url}");
    context.config_mut().build.dev_url = Some(url.clone());
    context.config_mut().build.frontend_dist = Some(tauri::utils::config::FrontendDist::Url(url));
    Ok(server)
}

fn show_startup_error(app: &tauri::App, title: &str, message: String) {
    use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
        // 隐藏不会停止页面加载；启动失败后不能让页面调用尚未初始化的业务服务。
        #[cfg(target_os = "linux")]
        if let Err(error) = window.navigate(tauri::Url::parse("about:blank").unwrap()) {
            eprintln!("[启动] 停止加载主窗口失败：{error}");
        }
    }
    let handle = app.handle().clone();
    app.dialog()
        .message(message)
        .title(title)
        .kind(MessageDialogKind::Error)
        .show(move |_| handle.exit(1));
}

#[cfg(target_os = "linux")]
fn startup_failure(
    mut context: tauri::Context<tauri::Wry>,
    message: String,
) -> Result<(), Box<dyn std::error::Error>> {
    if !linux_single_instance::graphical() {
        return Err(message.into());
    }
    eprintln!("{message}");
    context.config_mut().app.windows.clear();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            show_startup_error(app, "拾喵启动失败", message);
            Ok(())
        })
        .run(context)?;
    Ok(())
}

// Tauri 遇到 setup 返回 Err 会直接 panic，无法进入 Ready 清理实例名称。
fn startup_hook(
    initialize: impl FnOnce(&mut tauri::App) -> Result<(), Box<dyn std::error::Error>> + Send,
) -> impl FnOnce(&mut tauri::App) -> Result<(), Box<dyn std::error::Error>> + Send {
    move |app| {
        let result = initialize(app);
        #[cfg(target_os = "linux")]
        if let Err(error) = result {
            eprintln!("[启动] {error}");
            show_startup_error(app, "拾喵启动失败", error.to_string());
            return Ok(());
        }
        result
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let options = parse_launch_options(std::env::args().skip(1))?;
    RuntimeConfig::init(options.runtime)?;
    let name = if !RuntimeConfig::is_release() {
        "拾喵（开发版）"
    } else {
        "拾喵"
    };
    #[cfg(target_os = "linux")]
    let token = linux_single_instance::activation_token();
    #[cfg(target_os = "linux")]
    configure_linux_identity(name);
    let mut context = tauri::generate_context!();
    if options.minimized {
        let main = context
            .config_mut()
            .app
            .windows
            .iter_mut()
            .find(|w| w.label == "main")
            .ok_or("缺少主窗口配置")?;
        main.visible = false;
    }
    if !RuntimeConfig::is_release() {
        context.set_default_window_icon(Some(tauri::include_image!("icons/icon-dev.png")));
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    #[cfg(target_os = "linux")]
    let identity = match linux_single_instance::Identity::new(
        options.runtime,
        root,
        &context.config().identifier,
    ) {
        Ok(identity) => identity,
        Err(error) => return startup_failure(context, format!("无法确定数据目录：{error}")),
    };
    #[cfg(target_os = "linux")]
    let mut instance =
        match linux_single_instance::launch(identity.as_ref(), options.minimized, &token) {
            Ok(linux_single_instance::Launch::Continue(instance)) => instance,
            Ok(linux_single_instance::Launch::Forwarded) => return Ok(()),
            Err(message) => return startup_failure(context, message.into()),
        };
    #[cfg(target_os = "linux")]
    let web = match start_web(&mut context) {
        Ok(web) => web,
        Err(error) => {
            if let Some(instance) = &mut instance {
                instance.fail_and_release();
            }
            return startup_failure(context, format!("无法启动本地界面服务：{error}"));
        }
    };
    #[cfg(target_os = "linux")]
    let ready = Arc::new(AtomicBool::new(false));
    #[cfg(target_os = "linux")]
    let setup_ready = ready.clone();
    let desktop = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(services::archive::Batch::default())
        .setup(startup_hook(move |app| {
            // Test mode always gets disposable data, even in an optimized executable.
            let (data, label) = if RuntimeConfig::is_test() {
                #[cfg(debug_assertions)]
                if let Ok(port) = std::env::var("SOCIAL_E2E_FXEMBED_PORT") {
                    app.manage(services::collection::CollectionSource::with_loopback_fixture(port.parse()?));
                }
                let sandbox = tempfile::tempdir()?;
                let data = sandbox.path().to_owned();
                // WebDriver must not inherit host-specific agent roots or PATH detection.
                let home = std::env::var_os("SOCIAL_E2E_HOME").map(PathBuf::from)
                    .filter(|p| data.parent() == Some(p.as_path()))
                    .unwrap_or_else(|| data.clone());
                app.manage(models::harness::HarnessEnv::isolated(home));
                app.manage(models::startup::StartupEnv::isolated(data.clone(), None));
                app.manage(sandbox);
                (data, Some("E2E".into()))
            } else {
                let home = app.path().home_dir()?;
                app.manage(services::startup::local_env(home.clone(), std::env::current_exe().ok()));
                app.manage(services::harness::local_env(home));
                data_root(root, app.path().app_local_data_dir()?, RuntimeConfig::is_dev())?
            };
            #[cfg(target_os = "linux")]
            if let Some(identity) = identity {
                identity.verify(&data)?;
            }
            if let Some(label) = label {
                eprintln!(
                    "[DEV · {label}] 数据库：{}",
                    data.join("library.sqlite").display()
                );
                if let Some(window) = app.get_webview_window("main") {
                    window.set_title(&format!("{} [DEV · {label}]", window.title()?))?;
                }
            }
            match db::startup(&data) {
                Ok(lock) => { app.manage(lock); }
                Err(error) => {
                    let message = format!("{}\n{error}\n已停止启动。请退出其他客户端，检查磁盘空间及权限后重试。若仍失败，请保留原库并核对备份，勿删库或覆盖当前数据。", data.join("library.sqlite").display());
                    eprintln!("[数据库] {message}");
                    show_startup_error(app, "素材库启动失败", message);
                    return Ok(());
                }
            }
            let policy = commands::WindowClosePolicy::default();
            policy.close_to_tray.store(initial_close_preference(&data), Ordering::Release);
            app.manage(policy);
            app.manage(TrayAvailability::default());
            if let Err(error) = setup_tray(app, name, options.minimized) {
                eprintln!("[托盘] 无法创建图标：{error}");
                if options.minimized {
                    app.get_webview_window("main").ok_or("找不到主窗口")?.show()?;
                }
            }
            if let Some(project) = article_video_project(RuntimeConfig::get(), root, || app.path().resource_dir())? {
                services::archive::set_article_video_project(project)?;
            }
            app.manage(commands::DataRoot(data.clone()));
            app.manage(commands::PendingCookies::default());
            let release = RuntimeConfig::is_release();
            let cache = if release { app.path().app_cache_dir()? } else { data.join("cache") };
            static PRODUCT_VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
            let version = PRODUCT_VERSION.get_or_init(|| app.package_info().version.to_string());
            let updater = services::updates::Updater::new(data.clone(), cache.join("updates"), version, release);
            if release {
                tauri::async_runtime::spawn(updater.clone().schedule());
            }
            app.manage(updater);
            article_service().recover(&data).map_err(std::io::Error::other)?;
            short_post_service().recover(&data).map_err(std::io::Error::other)?;
            services::startup::recover_video_tasks(&data).map_err(std::io::Error::other)?;
            let server = social_api::ApiServerHandle::startup(data.clone());
            app.manage(tauri::async_runtime::block_on(server));
            match tauri::async_runtime::block_on(social_api::ArticleVideoServer::start()) {
                Ok(server) => { app.manage(server); }
                Err(_) => eprintln!("[播放] 无法启动本地视频播放服务"),
            }
            let post_data = data.clone();
            let post_port = commands::port_file(app.handle());
            let post_app = app.handle().clone();
            std::thread::Builder::new()
                .name("x-post-schedule".into())
                .spawn(move || {
                    let batch = post_app.state::<services::archive::Batch>();
                    loop {
                        if let Err(error) = tauri::async_runtime::block_on(
                            services::schedule::tick_posts(&post_data, post_port.as_deref(), &batch),
                        ) {
                            batch.posts_changed(Some(error.to_string()));
                        }
                        std::thread::sleep(std::time::Duration::from_secs(5));
                    }
                })?;
            tauri::async_runtime::spawn(services::replies::run(data.clone(), commands::port_file(app.handle())));
            let bilibili_data = data.clone();
            let bilibili_app = app.handle().clone();
            std::thread::Builder::new().name("bilibili-schedule".into()).spawn(move || {
                let batch = bilibili_app.state::<services::archive::Batch>();
                tauri::async_runtime::block_on(services::startup::run_bilibili_scheduler(&bilibili_data,&batch));
            })?;
            let youtube_data = data.clone();
            let youtube_app = app.handle().clone();
            std::thread::Builder::new()
                .name("youtube-schedule".into())
                .spawn(move || {
                    let batch = youtube_app.state::<services::archive::Batch>();
                    loop {
                        if let Err(error) = tauri::async_runtime::block_on(
                            services::schedule::tick_youtube(&youtube_data, &batch),
                        ) {
                            batch.youtube_changed(Some(error.to_string()));
                        }
                        std::thread::sleep(std::time::Duration::from_secs(5));
                    }
                })?;
            let port = commands::port_file(app.handle());
            let app = app.handle().clone();
            std::thread::Builder::new()
                .name("x-schedule".into())
                .spawn(move || {
                    let batch = app.state::<services::archive::Batch>();
                    loop {
                        if let Err(error) = services::schedule::tick_articles(&data, |run| {
                            tauri::async_runtime::block_on(services::collection::run(
                                &data,
                                port.as_deref(),
                                &batch,
                                services::collection::Job::ScheduledArticles(run),
                                |_| true,
                            )).map(|_| ())
                        }) {
                            batch.schedule_error(error.to_string());
                        }
                        std::thread::sleep(std::time::Duration::from_secs(5));
                    }
                })?;
            #[cfg(target_os = "linux")]
            setup_ready.store(true, Ordering::Release);
            Ok(())
        }))
        .on_page_load(|view, payload| {
            if view.label() == "main" && payload.event() == tauri::webview::PageLoadEvent::Started {
                if let Some(server) = view.try_state::<social_api::ArticleVideoServer>() {
                    article_service().stop_all(server.playback());
                }
            }
        })
        .on_window_event(|window, event| {
            let tauri::WindowEvent::CloseRequested { api, .. } = event else { return };
            if window.label() != "main" { return; }
            if let Some(server) = window.try_state::<social_api::ArticleVideoServer>() {
                article_service().stop_all(server.playback());
            }
            let (Some(policy), Some(tray)) = (window.try_state::<commands::WindowClosePolicy>(),window.try_state::<TrayAvailability>()) else { return };
            if should_hide_on_close(policy.close_to_tray.load(Ordering::Acquire),tray.0.load(Ordering::Acquire)) {
                match window.hide() {
                    Ok(()) => {
                        api.prevent_close();
                        // Hiding keeps the reader mounted; tell its WebView to unload the player.
                        // This fixed DOM signal needs no event IPC permissions for the loopback page.
                        if let Some(view) = window.get_webview_window("main") {
                            if let Err(error) = view.eval("window.dispatchEvent(new Event('window-hidden-to-tray'))") {
                                eprintln!("[窗口] 无法通知阅读器释放播放器：{error}");
                            }
                        }
                    }
                    Err(error) => eprintln!("[窗口] 隐藏失败，允许关闭：{error}"),
                }
            }
        })
        .invoke_handler(ipc_handler())
        .build(context)
        .expect("无法启动拾喵");
    #[cfg(target_os = "linux")]
    let stop_web = web.map(|server| {
        let handle = desktop.handle().clone();
        server.monitor(move || handle.exit(1))
    });
    desktop.run(move |app, event| {
        if matches!(event, tauri::RunEvent::Exit) {
            services::browser::stop_collection_waits();
            if !short_post_service().shutdown_x_post_jobs() {
                eprintln!("[退出] 等待 X 短文浏览器清理超时");
            }
            if !services::youtube::shutdown_ytd_invocations() {
                eprintln!("[退出] 等待 YouTube / B 站 ytd 清理超时");
            }
            if let Some(server) = app.try_state::<social_api::ArticleVideoServer>() {
                tauri::async_runtime::block_on(server.shutdown());
            }
        }
        if matches!(event, tauri::RunEvent::Exit) && !article_service().shutdown_x_article_jobs() {
            eprintln!("[退出] 等待 X 长文下载清理超时");
        }
        #[cfg(target_os = "linux")]
        if let Some(instance) = &mut instance {
            match event {
                tauri::RunEvent::Ready if ready.load(Ordering::Acquire) => {
                    instance.mark_ready(app.clone())
                }
                tauri::RunEvent::Ready | tauri::RunEvent::Exit => instance.fail_and_release(),
                _ => (),
            }
        }
        if matches!(event, tauri::RunEvent::Exit) {
            #[cfg(target_os = "linux")]
            if let Some(stop) = &stop_web {
                let _ = stop.send(());
            }
            if let Some(service) = app.try_state::<social_api::ApiServerHandle>() {
                tauri::async_runtime::block_on(service.shutdown());
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn article_video_project_resolves_only_the_selected_runtime() {
        let workspace = Path::new("/checkout");
        let result = |mode| {
            article_video_project(mode, workspace, || -> Result<PathBuf, ()> {
                panic!("does not need packaged resources")
            })
        };
        assert_eq!(
            result(Runtime::Dev),
            Ok(Some(
                workspace.join("vendor/youtube-video-download-help-skill")
            ))
        );
        assert_eq!(result(Runtime::Test), Ok(None));
        assert_eq!(
            article_video_project(Runtime::Release, workspace, || Ok::<_, ()>(PathBuf::from(
                "/installed"
            ))),
            Ok(Some(PathBuf::from("/installed/video-download")))
        );
        assert_eq!(
            article_video_project(Runtime::Release, workspace, || Err("no resources")),
            Err("no resources")
        );
    }

    #[test]
    fn launch_options_are_explicit_and_unambiguous() {
        let parse = |args: &[&str]| parse_launch_options(args.iter().map(|s| s.to_string()));
        for (arg, runtime) in [
            ("--runtime=dev", Runtime::Dev),
            ("--runtime=test", Runtime::Test),
            ("--runtime=release", Runtime::Release),
        ] {
            assert_eq!(
                parse(&[arg]),
                Ok(LaunchOptions {
                    runtime,
                    minimized: false
                })
            );
            for args in [[arg, "--minimized"], ["--minimized", arg]] {
                assert_eq!(
                    parse(&args),
                    Ok(LaunchOptions {
                        runtime,
                        minimized: true
                    })
                );
            }
            assert!(parse(&[arg, arg]).is_err());
            assert!(parse(&[arg, "--minimized", "--minimized"]).is_err());
            assert!(parse(&[arg, "--unknown"]).is_err());
        }
        assert!(parse(&[]).is_err());
        assert!(parse(&["--minimized"]).is_err());
        assert!(parse(&["--runtime=other"]).is_err());
        assert!(parse(&["--runtime=dev", "--runtime=release"]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn worktree_rejects_links_to_the_daily_library_before_recovery() {
        use std::fs;
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let daily = tmp.path().join("daily");
        let data = tmp.path().join("desktop/.local/data");
        fs::create_dir_all(data.parent().unwrap()).unwrap();
        fs::create_dir(&daily).unwrap();
        symlink(&daily, &data).unwrap();
        assert!(validate_worktree(&data, &daily).is_err());
        fs::remove_file(&data).unwrap();
        fs::create_dir(&data).unwrap();
        for name in ["library.sqlite", "window.json", "sync.json"] {
            let original = daily.join(name);
            let linked = data.join(name);
            fs::write(&original, b"daily").unwrap();
            fs::hard_link(&original, &linked).unwrap();
            assert!(validate_worktree(&data, &daily).is_err());
            fs::remove_file(&linked).unwrap();
            symlink(&original, &linked).unwrap();
            assert!(validate_worktree(&data, &daily).is_err());
            fs::remove_file(&linked).unwrap();
            validate_worktree(&data, &daily).unwrap();
        }
    }

    #[test]
    fn window_close_requires_preference_and_available_tray() {
        assert!(!should_hide_on_close(false, false));
        assert!(!should_hide_on_close(false, true));
        assert!(!should_hide_on_close(true, false));
        assert!(should_hide_on_close(true, true));
    }

    #[test]
    fn window_close_starts_safe_on_missing_or_corrupt_preferences() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!initial_close_preference(dir.path()));
        services::window::save(
            dir.path(),
            models::window::WindowSettings {
                close_to_tray: true,
                ..models::window::WindowSettings::default()
            },
        )
        .unwrap();
        assert!(initial_close_preference(dir.path()));
        std::fs::write(dir.path().join("window.json"), "{").unwrap();
        assert!(!initial_close_preference(dir.path()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn tray_availability_ignores_stale_registration_after_watcher_loss() {
        let registration = TrayRegistration {
            available: Default::default(),
            generation: Default::default(),
        };
        let ready = || registration.available.load(Ordering::Acquire);
        let first = registration.invalidate();
        assert!(!ready());
        registration.complete(first, true);
        assert!(ready());
        registration.invalidate();
        registration.complete(first, true);
        assert!(!ready());
        let second = registration.invalidate();
        registration.complete(second, false);
        assert!(!ready());
        let third = registration.invalidate();
        registration.complete(third, true);
        registration.complete(second, false);
        assert!(ready());
    }

    #[test]
    fn worktrees_keep_separate_libraries_and_schedules() {
        let tmp = tempfile::tempdir().unwrap();
        let primary = tmp.path().join("main");
        let daily = tmp.path().join("daily");
        std::fs::create_dir_all(primary.join(".git")).unwrap();
        assert_eq!(
            data_root(&primary, daily.clone(), false).unwrap(),
            (daily.clone(), None)
        );
        assert_eq!(
            data_root(&primary, daily.clone(), true).unwrap(),
            (primary.join("desktop/.local/data"), Some("主工作区".into()))
        );
        let module = tmp.path().join("module");
        std::fs::create_dir(&module).unwrap();
        std::fs::write(module.join(".git"), "gitdir: ../main/.git/modules/app\n").unwrap();
        std::fs::create_dir_all(primary.join(".git/modules/app")).unwrap();
        assert_eq!(
            data_root(&module, daily.clone(), true)
                .unwrap()
                .1
                .as_deref(),
            Some("主工作区")
        );
        let gitdir = primary.join(".git/worktrees/test");
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::write(gitdir.join("commondir"), "../..\n").unwrap();
        for name in ["feature-a", "feature-b"] {
            let root = tmp.path().join(name);
            std::fs::create_dir(&root).unwrap();
            let expected = root.join("desktop/.local/data");
            assert_eq!(data_root(&root, daily.clone(), true).unwrap().0, expected);
            std::fs::write(root.join(".git"), "gitdir: ../main/.git/worktrees/test").unwrap();
            assert_eq!(
                data_root(&root, daily.clone(), false).unwrap(),
                (daily.clone(), None)
            );
            let (data, label) = data_root(&root, daily.clone(), true).unwrap();
            assert_eq!(data, expected);
            assert!(label.unwrap().contains(name));
            assert!(!data.join("library.sqlite").exists());
            db::open(&data).unwrap();
            let config = services::schedule::configuration(&data).unwrap();
            assert!(!config.plan.enabled);
            let plan = models::schedule::Plan {
                enabled: true,
                times: vec!["08:00".into()],
                ..Default::default()
            };
            services::schedule::save(&data, config.settings, plan.clone()).unwrap();
            let reopened = data_root(&root, daily.clone(), true).unwrap().0;
            assert_eq!(
                services::schedule::configuration(&reopened).unwrap().plan,
                plan
            );
        }
        assert!(!daily.exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rgba_to_argb_converts_channel_order_and_downscales() {
        let rgba = [
            255, 0, 0, 255, 255, 0, 0, 255, //
            255, 0, 0, 255, 255, 0, 0, 255,
        ];
        let (w, h, argb) = rgba_to_argb_pixmap(&rgba, 2, 2, 1);
        assert_eq!((w, h), (1, 1));
        assert_eq!(argb, vec![255, 0xff, 0, 0]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn activation_slot_ignores_blank_and_consumes_once() {
        let slot = ActivationSlot::default();
        assert_eq!(slot.store("   ".into()), None);
        assert_eq!(slot.take(), None);

        assert_eq!(slot.store("tok-1".into()), None);
        assert_eq!(slot.store("tok-2".into()), Some("tok-1".into()));
        assert_eq!(slot.take(), Some("tok-2".into()));
        assert_eq!(slot.take(), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn menu_layout_exposes_show_and_quit_and_respects_filter() {
        let root = menu_layout(0, -1, &[]);
        assert_eq!(root.child_value(0).get::<i32>(), Some(0));
        let children = root.child_value(2);
        assert_eq!(children.n_children(), 2);
        for (index, (id, label)) in [(1, "显示拾喵"), (2, "退出")].into_iter().enumerate() {
            let child = children.child_value(index).child_value(0);
            assert_eq!(child.child_value(0).get::<i32>(), Some(id));
            let props = child
                .child_value(1)
                .get::<std::collections::HashMap<String, glib::Variant>>()
                .unwrap();
            assert_eq!(props["label"].str(), Some(label));
            assert_eq!(menu_item_props(id, &["label".into()]).unwrap().len(), 1);
        }
    }
}
