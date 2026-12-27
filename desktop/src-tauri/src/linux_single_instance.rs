//! Linux 会话内的实例归属与唤醒。注册、队列和窗口操作都留在主线程。
use super::{dev_data_dir, notify_stale_x11_token, present_main_window, Runtime, GDK_CURRENT_TIME};
use gio::{DBusCallFlags, DBusConnection, DBusError, DBusMethodInvocation};
use glib::variant::ToVariant;
use std::cell::RefCell;
use std::env;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

const PATH: &str = "/local/socialworkspace/desktop/Instance";
const INTERFACE: &str = "local.socialworkspace.desktop.SingleInstance";
const XML: &str = r#"<node><interface name="local.socialworkspace.desktop.SingleInstance">
    <method name="Activate"><arg name="token" type="s" direction="in"/></method>
</interface></node>"#;
const BUS: &str = "org.freedesktop.DBus";
const ACTIVATE_MS: i32 = 18_000;

fn release_base(xdg: Option<PathBuf>, home: Option<PathBuf>) -> PathBuf {
    xdg.filter(|p| p.is_absolute()).unwrap_or_else(|| {
        home.filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(glib::home_dir)
            .join(".local/share")
    })
}

// canonicalize 必须先解析已有的链接，再处理不存在部分的 ..，不能先折叠整个路径。
fn normalize(path: &Path) -> io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    for ancestor in path.ancestors() {
        match ancestor.canonicalize() {
            Ok(mut base) => {
                for part in path.strip_prefix(ancestor).unwrap().components() {
                    match part {
                        Component::ParentDir => {
                            base.pop();
                        }
                        Component::Normal(name) => base.push(name),
                        _ => (),
                    }
                }
                return Ok(base);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("无法确定数据目录"))
}

pub struct Identity {
    path: PathBuf,
    name: String,
}

impl Identity {
    pub fn new(runtime: Runtime, root: &Path, identifier: &str) -> io::Result<Option<Self>> {
        let (mode, data) = match runtime {
            Runtime::Test => return Ok(None),
            Runtime::Dev => ("dev", dev_data_dir(root)),
            Runtime::Release => (
                "release",
                release_base(
                    env::var_os("XDG_DATA_HOME").map(PathBuf::from),
                    env::var_os("HOME").map(PathBuf::from),
                )
                .join(identifier),
            ),
        };
        let path = normalize(&data)?;
        let digest = glib::compute_checksum_for_data(
            glib::ChecksumType::Sha256,
            path.as_os_str().as_encoded_bytes(),
        )
        .expect("GLib supports SHA-256");
        Ok(Some(Self {
            path,
            name: format!("local.socialworkspace.desktop.Instance.{mode}.d{digest}"),
        }))
    }

    pub fn verify(&self, data: &Path) -> io::Result<()> {
        if self.path != normalize(data)? {
            return Err(io::Error::other("启动时数据目录发生变化，已停止启动"));
        }
        Ok(())
    }
}

fn clean_token(token: &str) -> Option<&str> {
    let token = token.trim();
    (!token.is_empty() && token.len() <= 4096 && !token.contains('\0')).then_some(token)
}

fn has_display(key: &str) -> bool {
    env::var_os(key).is_some_and(|s| !s.is_empty())
}

pub fn graphical() -> bool {
    has_display("WAYLAND_DISPLAY") || has_display("DISPLAY")
}

pub fn activation_token() -> String {
    let wayland =
        has_display("WAYLAND_DISPLAY") || env::var("XDG_SESSION_TYPE").as_deref() == Ok("wayland");
    let xdg = env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default();
    let startup = env::var("DESKTOP_STARTUP_ID").unwrap_or_default();
    select_token(wayland, &xdg, &startup).to_owned()
}

fn select_token<'a>(wayland: bool, xdg: &'a str, startup: &'a str) -> &'a str {
    clean_token(if wayland { xdg } else { "" })
        .or_else(|| clean_token(startup))
        .unwrap_or_default()
}

fn bus_call(
    connection: &DBusConnection,
    method: &str,
    args: glib::Variant,
) -> Result<glib::Variant, glib::Error> {
    connection.call_sync(
        Some(BUS),
        "/org/freedesktop/DBus",
        BUS,
        method,
        Some(&args),
        None,
        DBusCallFlags::NONE,
        2_000,
        gio::Cancellable::NONE,
    )
}

fn request_name(connection: &DBusConnection, name: &str) -> Result<bool, glib::Error> {
    const DO_NOT_QUEUE: u32 = 0x4;
    match bus_call(connection, "RequestName", (name, DO_NOT_QUEUE).to_variant())?.get::<(u32,)>() {
        Some((1 | 4,)) => Ok(true),
        Some((3,)) => Ok(false),
        _ => Err(glib::Error::new(DBusError::Failed, "申请实例名称返回异常")),
    }
}

fn owner_gone(error: &glib::Error, has_owner: impl FnOnce() -> Option<bool>) -> bool {
    error.matches(DBusError::ServiceUnknown)
        || error.matches(DBusError::NameHasNoOwner)
        || (error.matches(DBusError::NoReply) && has_owner() == Some(false))
}

fn activate(connection: &DBusConnection, name: &str, token: &str) -> Result<(), glib::Error> {
    connection
        .call_sync(
            Some(name),
            PATH,
            INTERFACE,
            "Activate",
            Some(&(token,).to_variant()),
            Some(glib::VariantTy::UNIT),
            DBusCallFlags::NO_AUTO_START,
            ACTIVATE_MS,
            gio::Cancellable::NONE,
        )
        .map(|_| ())
}

#[derive(Default)]
struct Pending {
    calls: Vec<DBusMethodInvocation>,
    token: Option<String>,
    stale: Vec<String>,
}

impl Pending {
    fn push(&mut self, token: &str, call: DBusMethodInvocation) {
        if let Some(token) = clean_token(token) {
            if let Some(old) = self.token.replace(token.to_owned()) {
                if old != token {
                    self.stale.push(old);
                }
            }
        }
        self.calls.push(call);
    }

    fn reply(self, result: Result<(), String>) {
        for call in self.calls {
            match &result {
                Ok(()) => call.return_value(None),
                Err(message) => call.return_error(DBusError::Failed, message),
            }
        }
    }
}

type Present = Box<dyn Fn(Option<&str>, Vec<String>) -> Result<(), String>>;

enum State {
    Starting(Pending),
    Ready(Present),
    Failed,
}

impl State {
    fn receive(&mut self, token: &str, call: DBusMethodInvocation) {
        match self {
            Self::Starting(pending) => pending.push(token, call),
            Self::Ready(present) => match present(clean_token(token), Vec::new()) {
                Ok(()) => call.return_value(None),
                Err(message) => call.return_error(DBusError::Failed, &message),
            },
            Self::Failed => call.return_error(DBusError::Failed, "拾喵不可用"),
        }
    }
}

pub struct Instance {
    connection: DBusConnection,
    name: String,
    registration: Option<gio::RegistrationId>,
    state: Rc<RefCell<State>>,
    owned: bool,
}

pub enum Launch {
    Continue(Option<Instance>),
    Forwarded,
}

pub fn launch(
    identity: Option<&Identity>,
    minimized: bool,
    token: &str,
) -> Result<Launch, &'static str> {
    let Some(identity) = identity else {
        return Ok(Launch::Continue(None));
    };
    let registered = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
        .and_then(|connection| Instance::register(connection, &identity.name));
    match registered {
        Ok(instance) => instance.decide(minimized, token),
        Err(error) => {
            eprintln!("[单实例] 会话通信不可用，仍由素材库锁保护：{error}");
            Ok(Launch::Continue(None))
        }
    }
}

impl Instance {
    fn register(connection: DBusConnection, name: &str) -> Result<Self, glib::Error> {
        let interface = gio::DBusNodeInfo::for_xml(XML)?
            .lookup_interface(INTERFACE)
            .expect("单实例接口定义");
        let state = Rc::new(RefCell::new(State::Starting(Pending::default())));
        let listener = state.clone();
        let registration = connection
            .register_object(PATH, &interface)
            .method_call(move |_, _, _, _, method, params, call| {
                if method == "Activate" {
                    let token = params.child_value(0);
                    listener
                        .borrow_mut()
                        .receive(token.str().unwrap_or_default(), call);
                } else {
                    call.return_error(DBusError::UnknownMethod, "未知唤醒方法");
                }
            })
            .build()?;
        let mut instance = Self {
            connection,
            name: name.to_owned(),
            registration: Some(registration),
            state,
            owned: false,
        };
        instance.owned = request_name(&instance.connection, name)?;
        Ok(instance)
    }

    fn decide(mut self, minimized: bool, token: &str) -> Result<Launch, &'static str> {
        if self.owned {
            return Ok(Launch::Continue(Some(self)));
        }
        if minimized {
            return Ok(Launch::Forwarded);
        }
        let Err(error) = activate(&self.connection, &self.name, token) else {
            return Ok(Launch::Forwarded);
        };
        if owner_gone(&error, || {
            bus_call(&self.connection, "NameHasOwner", (&self.name,).to_variant())
                .ok()?
                .get::<(bool,)>()
                .map(|v| v.0)
        }) {
            self.owned = request_name(&self.connection, &self.name)
                .map_err(|_| "无法重新申请拾喵实例名称")?;
            if self.owned {
                return Ok(Launch::Continue(Some(self)));
            }
        }
        // 对端错误正文可能含凭据，日志只记阶段和错误码。
        if error.matches(gio::IOErrorEnum::TimedOut) {
            eprintln!("[单实例] Activate 等待 {ACTIVATE_MS} 毫秒超时");
        } else {
            eprintln!(
                "[单实例] Activate 失败：{:?}，代码 {}",
                error.domain(),
                error.code()
            );
        }
        Err("拾喵已在启动或暂时无响应，无法唤醒，请稍后重试。")
    }

    pub fn mark_ready(&self, app: tauri::AppHandle) {
        self.set_presenter(Box::new(move |token, stale| {
            for old in stale {
                notify_stale_x11_token(&app, Some(old));
            }
            present_main_window(&app, token, GDK_CURRENT_TIME)
        }));
    }

    fn set_presenter(&self, present: Present) {
        let mut state = self.state.borrow_mut();
        let State::Starting(pending) = &mut *state else {
            return;
        };
        let mut pending = std::mem::take(pending);
        if !pending.calls.is_empty() {
            let result = present(pending.token.as_deref(), std::mem::take(&mut pending.stale));
            pending.reply(result);
        }
        *state = State::Ready(present);
    }

    pub fn fail_and_release(&mut self) {
        if let State::Starting(pending) = self.state.replace(State::Failed) {
            pending.reply(Err("拾喵启动失败或已退出".into()));
        }
        if let Some(id) = self.registration.take() {
            if let Err(error) = self.connection.unregister_object(id) {
                eprintln!("[单实例] 注销唤醒对象失败：{error}");
            }
        }
        // 与托盘共享连接，仅释放自己的名称。
        if std::mem::take(&mut self.owned) {
            if let Err(error) =
                bus_call(&self.connection, "ReleaseName", (&self.name,).to_variant())
            {
                eprintln!("[单实例] 释放名称失败：{error}");
            }
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.fail_and_release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::time::{Duration, Instant};

    #[test]
    fn identity_is_stable_before_creation_and_checks_the_final_path() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let actual = root.join("workspace");
        std::fs::create_dir(&actual).unwrap();
        symlink(&actual, root.join("alias")).unwrap();
        let early = Identity::new(Runtime::Dev, &root.join("alias/missing/./../"), "")
            .unwrap()
            .unwrap();
        assert!(!actual.join("missing").exists());
        assert!(!dev_data_dir(&actual).exists());
        std::fs::create_dir_all(dev_data_dir(&actual)).unwrap();
        let late = Identity::new(Runtime::Dev, &actual, "").unwrap().unwrap();
        assert_eq!(early.name, late.name);
        assert!(early
            .name
            .starts_with("local.socialworkspace.desktop.Instance.dev.d"));
        early.verify(&dev_data_dir(&actual)).unwrap();
        assert!(early.verify(&dev_data_dir(root)).is_err());
        assert_ne!(
            early.name,
            Identity::new(Runtime::Dev, root, "").unwrap().unwrap().name
        );
        assert!(Identity::new(Runtime::Test, root, "").unwrap().is_none());
        assert!(matches!(
            launch(None, false, ""),
            Ok(Launch::Continue(None))
        ));
    }

    #[test]
    fn release_paths_tokens_and_retry_policy() {
        assert_eq!(
            release_base(Some("relative".into()), Some("/home/test".into())),
            Path::new("/home/test/.local/share")
        );
        assert_eq!(release_base(Some("/data".into()), None), Path::new("/data"));
        assert_eq!(
            release_base(None, Some(PathBuf::new())),
            glib::home_dir().join(".local/share")
        );
        assert_eq!(select_token(true, "  ok ", "fallback"), "ok");
        assert_eq!(select_token(true, " ", " fallback "), "fallback");
        assert_eq!(select_token(false, "ignored", "startup"), "startup");
        assert_eq!(select_token(false, "ignored", ""), "");
        for invalid in [" ", "bad\0token", &"a".repeat(4097)] {
            assert_eq!(clean_token(invalid), None);
        }
        let error = |kind| glib::Error::new(kind, "test");
        for kind in [DBusError::ServiceUnknown, DBusError::NameHasNoOwner] {
            assert!(owner_gone(&error(kind), || panic!()));
        }
        assert!(owner_gone(&error(DBusError::NoReply), || Some(false)));
        assert!(!owner_gone(&error(DBusError::NoReply), || Some(true)));
        assert!(!owner_gone(&error(DBusError::NoReply), || None));
        assert!(!owner_gone(&error(DBusError::Timeout), || panic!()));
        assert!(!owner_gone(&error(DBusError::Failed), || panic!()));
    }

    fn connection() -> DBusConnection {
        DBusConnection::for_address_sync(
            &env::var("DBUS_SESSION_BUS_ADDRESS").unwrap(),
            gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
                | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
            None,
            gio::Cancellable::NONE,
        )
        .unwrap()
    }

    fn pump_until(done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < deadline, "未收到预期的 D-Bus 调用或答复");
            if !glib::MainContext::default().iteration(false) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    #[test]
    fn isolated_session() {
        if env::var_os("SOCIAL_INSTANCE_TEST_CHILD").is_none() {
            let home = tempfile::tempdir().unwrap();
            let status = std::process::Command::new("dbus-run-session")
                .arg("--")
                .arg(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "linux_single_instance::tests::isolated_session",
                    "--nocapture",
                ])
                .env("SOCIAL_INSTANCE_TEST_CHILD", "1")
                .env("HOME", home.path())
                .env_remove("XDG_DATA_HOME")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let id = Identity::new(Runtime::Release, Path::new("/"), "test.app")
            .unwrap()
            .unwrap();
        assert_eq!(id.path, glib::home_dir().join(".local/share/test.app"));
        assert!(id
            .name
            .starts_with("local.socialworkspace.desktop.Instance.release.d"));
        let first = connection();
        let second = connection();
        let mut server = Instance::register(first.clone(), &id.name).unwrap();
        assert!(server.owned);
        let contender = Instance::register(second.clone(), &id.name).unwrap();
        assert!(!contender.owned);
        assert!(matches!(contender.decide(true, ""), Ok(Launch::Forwarded)));
        let replies = Rc::new(RefCell::new(Vec::new()));
        let send = |token: &str| {
            let replies = replies.clone();
            second.call(
                Some(&id.name),
                PATH,
                INTERFACE,
                "Activate",
                Some(&(token,).to_variant()),
                Some(glib::VariantTy::UNIT),
                DBusCallFlags::NONE,
                5000,
                gio::Cancellable::NONE,
                move |result| replies.borrow_mut().push(result),
            );
        };
        let queued = |server: &Instance, count| matches!(&*server.state.borrow(), State::Starting(p) if p.calls.len() == count);
        for token in ["old", " new ", ""] {
            send(token);
        }
        pump_until(|| queued(&server, 3));
        assert!(replies.borrow().is_empty());
        let shown = Rc::new(RefCell::new(Vec::new()));
        let log = shown.clone();
        server.set_presenter(Box::new(move |token, stale| {
            log.borrow_mut()
                .push((token.unwrap_or_default().to_string(), stale));
            if token == Some("fail") {
                Err("主窗口缺失".into())
            } else {
                Ok(())
            }
        }));
        pump_until(|| replies.borrow().len() == 3);
        assert!(replies.borrow().iter().all(Result::is_ok));
        assert_eq!(
            *shown.borrow(),
            [("new".to_string(), vec!["old".to_string()])]
        );
        send("fail");
        pump_until(|| replies.borrow().len() == 4);
        assert!(replies.borrow()[3]
            .as_ref()
            .unwrap_err()
            .matches(DBusError::Failed));
        server.fail_and_release();
        assert!(!first.is_closed());
        let mut restarting = Instance::register(first.clone(), &id.name).unwrap();
        assert!(restarting.owned);
        send("waiting");
        send("");
        pump_until(|| queued(&restarting, 2));
        let contender = Instance::register(second.clone(), &id.name).unwrap();
        assert!(!contender.owned);
        restarting.fail_and_release();
        pump_until(|| replies.borrow().len() == 6);
        assert!(replies.borrow()[4..]
            .iter()
            .all(|r| r.as_ref().unwrap_err().matches(DBusError::Failed)));
        let Ok(Launch::Continue(Some(recovered))) = contender.decide(false, "") else {
            panic!("原实例退出后应能重新申请")
        };
        assert!(recovered.owned);
        assert!(!request_name(&first, &id.name).unwrap());
    }
}
