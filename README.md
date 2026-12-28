# 内容工作台 · Cargo Workspace

下文命令从桌面仓库根目录执行。先看[工程模块划分](docs/工程模块划分.md)，再按功能查阅[技术文档](docs/README.md)。

## 初始化和启动

Linux 首次使用前，执行 `sudo install -d -m 700 -o "$(id -un)" /var/lib/pickmeow` 创建当前用户专用目录。后续构建请使用普通用户。

独立克隆时可用 `git clone --recurse-submodules <桌面仓库地址>`。视频下载工具由本仓库的 `.gitmodules` 锁定来源、Git 提交锁定版本。更新依赖时只提交 `vendor/youtube-video-download-help-skill` 的版本指针，不复制源码。

```sh
git submodule update --init --recursive
cd desktop
npm ci
npm run rust:deps                    # Linux 初始化或校验公共库；缺失、损坏时按需修复
npm run db:init
npm run db:info
npm run tauri dev
```

启动前确认目标库是当前工作区的 `desktop/.local/data/library.sqlite`。已有快照不会被覆盖。无论主工作区还是关联 worktree，开发版与调试构建均使用各自工作区的 `desktop/.local/data/`，只有正式打包版使用系统应用数据目录。

## 系统设置 / 开机自启动

Linux 正式版在「系统设置 → 启动管理」中点击开关即生效。开机自动启动指登录图形桌面后启动；可选「启动时最小化到托盘」，手动从菜单打开仍显示主窗口。托盘菜单可显示窗口或退出。

状态以 `$XDG_CONFIG_HOME/autostart/social-desktop.desktop`（默认位于 `~/.config/autostart/`）为准，关闭自启即删除该文件。开发版、测试版和非 Linux 平台不读写自启动项。

## 系统设置 / 窗口行为

默认关闭主窗口即退出。开启「关闭窗口时最小化到托盘」后，点击 × 隐藏主窗口，定时采集和接口服务继续运行；托盘不可用时仍直接退出。要完全退出，请在托盘菜单选择「退出」。开发版和正式版均可设置，偏好分别保存到各自数据目录的 `window.json`。

## 接口服务

SQLite V9 新增单行接口配置；首次打开或从 V8 升级后默认关闭。桌面左下「接口服务」可设置监听 IP、端口和 Token，保存即生效。本机使用建议填写 `127.0.0.1`；`0.0.0.0` 会允许所有网卡接入，HTTP 没有传输加密，只在可信网络使用。配置、备份和复制的 MCP 配置含令牌，请妥善保护。

[REST 与 MCP 契约](docs/技术方案/对外数据接口与MCP服务.md)共用一个端口。设置环境变量 `API_TOKEN` 后，可在本机用 `curl -H "Authorization: Bearer $API_TOKEN" http://127.0.0.1:18321/api/v1/authors` 验证；MCP 客户端使用 Streamable HTTP、同一请求头和 `/mcp` 端点。跨机连接请将地址替换为服务所在机器的可达 IP。

在同页「代理接入」可为本机 Codex、Pi、OpenCode、Antigravity、Claude Code 同步 `social-workspace` MCP 与 `social-library` Skill。先保存有效 Token，再选择单项配置或「一键同步全部」。保存端口或令牌不会自动改写客户端；看到「需更新」时请重新同步并重载客户端。移除仅清理本应用条目和对应 Skill 目录，配置旁的 `.social-workspace.bak` 备份可能含旧凭据。路径、JSONC 限制和验证步骤见[代理接入方案](docs/技术方案/对外数据接口-代理MCP与Skill自动配置.md)。

## 检查与构建

在 `desktop/` 运行：

```sh
npm run check                         # 十项统一检查，Rust 覆盖整个 Workspace
node --test scripts/*.test.mjs        # 暂存快照、提交钩子和 worktree 隔离
npm run test:e2e                      # Ubuntu，需 Xvfb 和 WebKitWebDriver
npm run tauri build -- --debug --no-bundle
```

### Linux 第三方二进制库

以下流程仅针对当前 Linux 主机。先安装 Python 3.11+、Rust/Cargo 和[桌面构建依赖](desktop/README.md#本机启动)。在 `desktop/` 执行 `npm run rust:deps`。首次初始化可能下载源码，按独立工程 [third-party/Cargo.toml](third-party/Cargo.toml) 的统一 features 和 `third-party/Cargo.lock` 以 `--locked --release` 构建直接、间接依赖，发布二进制库和 Tauri 权限、脚本等元数据。业务工作区的 `Cargo.toml`、`Cargo.lock` 只管理自研工程，不在业务成员中添加第三方源码依赖。

- 公共根由[初始化脚本](scripts/binary-repo.py)的 `REPO` 和 [Cargo 配置](.cargo/config.toml) 共同指定，不是各 worktree 自己的目录。两个第三方清单文件的内容共同决定规格子目录；同规格的主工作区、关联 worktree、暂存快照、开发、测试和正式构建引用同一发布版本。`.native-target/` 仅供初始化增量构建，业务产物仍在各自的 `target/`，暂存检查另用独立目录。
- 重跑初始化会核对编译器、清单、锁文件、Cargo 配置及产物校验和。匹配则不调用 Cargo；失配、缺失或损坏时按需构建并校验，成功后才切换发布链接。不要清空公共库或手改产物。普通构建不自动初始化，也不回退编译第三方源码；遇到缺库或规格不符先重跑初始化。
- 日常只保留一份已发布二进制。初始化在 `init.lock` 内确认发布索引、发布文件与 `.native-target/release/` 中对应的 `.rlib`、`.so` 校验和一致，先原子保存文件名、摘要及原时间到 `.native-target/published.json`，再去掉重复缓存。其他增量文件和旧库不清理。仅更新时临时恢复独立可写副本（本机约需 771 MiB 额外空间），不修改发布文件的内容、权限或时间。不能从可信发布文件恢复的产物交由 Cargo 按需重编。中断后重跑 `npm run rust:deps`；恢复记录异常或缓存目录被符号链接重定向时检查会停止，先核对报错路径，不要清空整个缓存。隔离测试：在桌面仓库根目录运行 `python3 -B scripts/test_binary_repo.py`。
- **有意变更依赖规格时**，更新 `third-party/Cargo.toml` 和相应锁文件，再从 `desktop/` 执行 `npm run rust:deps -- --update-config`。普通初始化遇到规格路径变化会停止；显式同步只替换 [Cargo 配置](.cargo/config.toml) 中的规格路径，不生成新增的依赖映射。直接依赖或 Tauri 元数据变化时，还须对应调整 `rustflags`、`rustdocflags` 或 `[env]`，重新校验，连同清单、锁文件一起评审提交。仅改业务代码无需同步。

**原生 Cargo。** 从桌面仓库根目录或其子目录执行，让 Cargo 发现 `.cargo/config.toml` 中的 `--extern`、依赖搜索路径和 Tauri 环境变量。在仓库外仅传 `--manifest-path` 不会加载该配置；不要用环境变量覆盖这些编译参数。以下命令在桌面仓库根目录执行，不需要生成替代工作区或使用编译器包装器：

```sh
cargo check --workspace --locked
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked
cargo build --workspace --locked
cargo build --workspace --locked --release
```

**验证范围。** 在桌面仓库根目录运行 `python3 -B scripts/verify-binary-repo.py`（需 bwrap）。它在无网络、空 Cargo 缓存、无旧业务 target 的临时环境中只读挂载当前规格的可信发布库，执行上面五项，按 Cargo JSON 事件统计非 fresh 产物，核对自研成员及调试、正式可执行文件。此验证不替代 `npm run check` 或真实启动、打包验收。

公共库、依赖和构建规格不变时，开发启动、Debug、测试、各 worktree、暂存检查、Release 和 DEB 打包每个入口的第三方重编数都必须为 **0**。逐项保留实际构建日志，分开记录自研与第三方重编数量、原因及未验证项。DEB 另在 `desktop/` 用 `xvfb-run -a python3 -B tests/e2e/deb_smoke.py /实际路径/包名.deb` 验证解包启动，使用隔离数据，不用日常库。

## 版本号与 GitHub Actions 发布

在 `desktop/` 下查看和校验版本：

```sh
npm run version:show     # 查看当前版本
npm run version:check    # 核对版本格式、清单、锁文件和打包配置
```

准备发布时，按改动类型**只执行一条**。以下示例都从 `0.1.0` 开始：

```sh
npm run version:patch    # 修复问题：0.1.0 → 0.1.1
npm run version:minor    # 新增功能：0.1.0 → 0.2.0
npm run version:major    # 重大升级：0.1.0 → 1.0.0
```

升版命令只更新本地清单和锁文件，不提交、不发布。请在仓库根目录的 [CHANGELOG.md](CHANGELOG.md) 中写入对应的二级标题（如 `## 0.1.1`）和更新说明，与版本文件一起提交。仅在本地重新打包用 `npm run build:deb`，无需升版。

GitHub `main` 收到推送后，[Release PickMeow](.github/workflows/release.yml) 会比较推送前后的版本号。版本不变就跳过构建；升版后自动检查、构建 Ubuntu x64 DEB、验证安装包能否启动，全部通过后发布。

用已登录的 GitHub CLI（`gh`）查看进度。将 `RUN_ID` 换成列表中对应的运行编号：

```sh
gh run list -R zcb617/PickMeow -w release.yml -b main --event push --limit 10
gh run watch RUN_ID -R zcb617/PickMeow                 # 实时查看进度
gh run view RUN_ID -R zcb617/PickMeow --log-failed     # 查看失败步骤的日志
gh release view v0.1.1 -R zcb617/PickMeow              # 换成实际标签，核对说明和附件
```

**仅在临时故障排除后重试。** `RUN_ID` 必须是原来失败的 `main` 推送任务编号，不是提交号。下面的命令会重新构建原提交，成功后会正式发布。若要修改代码或更新说明，请修复后重新升版。

```sh
gh workflow run release.yml -R zcb617/PickMeow --ref main -f failed_run_id=RUN_ID
```

## Git 钩子

在 `desktop/` 执行 `npm ci` 时，`prepare` 把本仓库的 `core.hooksPath` 设为 `.githooks`。已有自定义钩子时先协调；`--ignore-scripts` 不执行此设置。新开发工作区从桌面仓库创建，例如 `git worktree add -b feature-test /path/to/feature-test`（目标应在运营仓库外）。初始化及失败重试见[桌面工程说明](desktop/README.md#新建开发工作区)。
