# Linux 桌面单实例与 Dock 唤醒

同一 Linux 会话 D-Bus 总线上，运行环境与数据目录相同的拾喵实例只启动一套。Dock 或应用菜单再次打开时，已有进程显示原窗口，保留正在浏览的页面和后台任务。此机制不依赖托盘是否可用，也不替代 SQLite 素材库锁。非 Linux 不通过此 D-Bus 机制转交启动。

## 1. 为什么在桌面启动入口处理

关闭到托盘是隐藏窗口，进程仍持有 `library.lock`。如果再次打开时先启动第二套界面服务、再等数据库锁失败，文件锁不能把“显示窗口”的意图交给原进程，锁错误也可能有其他原因。Linux 入口复用已有的 GIO 会话 D-Bus，在本地界面服务、Tauri 窗口及数据库初始化前处理实例归属；实例分属不同会话总线、旧版未注册或会话总线不可用时，仍由[数据库启动与锁](../../social-dao/src/db.rs)保护数据。无需撤销库锁、修改全局应用标识或另开监听端口。

## 2. 实例身份与隔离

[实例控制器](../../desktop/src-tauri/src/linux_single_instance.rs)使用 `local.socialworkspace.desktop.Instance.<运行环境>.d<目录摘要>`。摘要来自规范化绝对数据路径的原始字节；不使用 PID、版本、临时端口或工作区名称。申请前不创建数据目录：先规范化最深的已有祖先（解析现有符号链接），再拼接尚不存在的部分并处理 `..`，使首次创建目录前后保持同一身份。

| 运行环境 | 数据目录依据 |
| --- | --- |
| `release` | 与 Tauri 正式版应用数据目录对齐：绝对 `XDG_DATA_HOME`，否则用非空 `HOME`（无则用 GLib home）下的 `.local/share`，再加 Tauri 应用标识。 |
| `dev` | `<工作区>/desktop/.local/data`，不同工作区可以独立运行，不借用正式版身份。 |
| `test` | 每次使用独立临时数据，不申请单实例名称。 |

Tauri `setup` 取得实际数据目录后会校验它与启动早期计算的路径一致，不一致则停止启动并释放实例名称。规范化只用于身份，不豁免开发工作区路径隔离检查或数据库加锁。

## 3. 启动与唤醒协议

1. 桌面入口解析运行环境和 `--minimized`，在构建窗口前读取本次桌面激活凭据。实例控制器先注册对象，再调用 `RequestName(DO_NOT_QUEUE)`；D-Bus 原子决定归属，不用先查询再竞争，也不替换已有持有者。
2. 取得名称者进入 `start_web` 和 Tauri 初始化。在 `RunEvent::Ready` 确认 `setup` 已完成后，接入主窗口显示逻辑。若 `start_web` 失败，在提示前注销并释名；若 `setup` 失败，`Ready` 分支不会标记实例可用，并拒绝等待的请求、注销对象和释放名称。正常退出在 `RunEvent::Exit` 显式清理，不依赖 `main` 局部变量析构。
3. 名称被占用时，普通启动调用既有实例的 `Activate`，收到确认后退出，不创建第二套窗口或后台服务。重复的 `--minimized` 安静退出，不显示也不隐藏已有窗口。首次带此参数启动以及托盘失效兜底见[系统设置与开机自启动](系统设置与开机自启动方案.md)。

协议对象路径为 `/local/socialworkspace/desktop/Instance`，接口为 `local.socialworkspace.desktop.SingleInstance`，仅有 `Activate(in s token) → ()`，失败通过标准 D-Bus Error 返回，不接收任意命令、文件路径或业务请求。一次 `Activate` 的等待上限为 **18 秒**；名称查询、申请与释放各有独立的 2 秒调用限时。

GIO 对象回调和待处理的 `DBusMethodInvocation` 留在主线程（不是 `Send`/`Sync`），而不是放进 `Builder::setup` 或共享应用状态。就绪前若已收到唤醒请求，会合并窗口显示并分别答复等待者。控制器和托盘复用会话连接；清理时只注销自己的对象并释放自己的名称，不关闭共享连接。

## 4. 显示请求与操作系统焦点

Wayland 优先使用 `XDG_ACTIVATION_TOKEN`，否则取 `DESKTOP_STARTUP_ID`；无有效值时传空串。凭据去除首尾空白、拒绝含空字节或超过 4096 字节的值，不写入日志。合并唤醒时使用最新的非空凭据，X11 下通知桌面结束被替代的启动凭据。唤醒调用和托盘复用 [桌面入口的 `present_main_window`](../../desktop/src-tauri/src/main.rs)，但不借用托盘上一次点击的凭据。窗口不存在或回退显示失败时拒绝；确认只表示原进程已处理显示请求，不保证窗口管理器一定移交键盘焦点。

[正式版 `.desktop` 入口](../../desktop/resources/linux/social-desktop.desktop)执行 `social-desktop --runtime=release`，没有 `--minimized`，因此能唤醒由自启动静默拉起的实例。开发入口由[开发图标脚本](../../desktop/scripts/dev-icon.mjs)从[模板](../../desktop/resources/linux/social-desktop-dev.desktop)生成对应工作区的应用 ID，执行 `npm run tauri dev`。重复打开开发入口时，[启动器](../../desktop/scripts/linux-launch.mjs)可能先拉起第二个 Vite 与 `cargo run`；新桌面进程完成转交并正常退出后，该次启动器关闭自己的 Vite，不影响先前实例。

## 5. 故障边界与验证入口

| 条件 | 行为 |
| --- | --- |
| 冷启动期间重复点击或原实例无响应 | 等待唤醒确认；失败时在图形会话显示启动错误并以非零状态退出，无图形环境返回错误。不因超时另启一套。 |
| 唤醒过程中原名称失去持有者 | 仅在 `ServiceUnknown`、`NameHasNoOwner`，或 `NoReply` 且 `NameHasOwner` 确认无持有者时，允许重新申请一次独占名称。重新争用失败不循环重试。 |
| D-Bus 连接、注册或首次申请失败 | 记录会话通信不可用并走常规启动，由独立的 `library.lock` 继续保护数据；不承诺唤醒。真实库锁冲突仍按数据库错误处理。 |
| 托盘服务丢失或重新注册 | 不影响实例名称；不把托盘注册状态当作实例是否可唤醒的判断依据。 |

维护时先阅读[桌面入口](../../desktop/src-tauri/src/main.rs)和[实例控制器及隔离会话测试](../../desktop/src-tauri/src/linux_single_instance.rs)，核对目录不存在时的身份、启动并发、超时、释名、启动失败与共享连接边界。实际焦点行为应在隔离数据的 Wayland/X11 桌面用 Dock 图标验证：关闭到托盘后打开同一入口，确认仍是原进程和阅读窗口；再验证已有实例接到静默启动不会改变可见状态、不同工作区只唤醒各自窗口。D-Bus 测试有回复并不能代替窗口管理器验收。
