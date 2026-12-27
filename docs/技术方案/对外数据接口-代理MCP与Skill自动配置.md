# 为本机 AI 客户端配置 MCP 和 Skill

在桌面端「接口服务」保存有效的监听地址、端口和访问令牌，再到「代理接入」检查客户端。同步会写入两项：名为 `social-workspace` 的[只读 MCP 服务](对外数据接口与MCP服务.md)，以及说明如何检索素材的 [social-library 技能](../../social-service/src/services/harness/social-library/SKILL.md)。写入后按客户端要求重载配置。

## 地址与文件位置

[接入服务](../../social-service/src/services/harness.rs)读取已保存的配置。`0.0.0.0` 映射为 `127.0.0.1`，`::` 映射为 `[::1]`；其余 IP 使用原地址，IPv6 带方括号。写入的地址形如 `http://127.0.0.1:18321/mcp`，鉴权使用 Bearer 请求头。同步可以在服务停止时完成；文件一致不代表接口正在监听。

| 客户端 | 默认根目录 | MCP 文件与配置项 |
| --- | --- | --- |
| Codex | `~/.codex` | `config.toml` → `mcp_servers.social-workspace`，使用 `http_headers` |
| Pi | `~/.pi/agent` | `mcp.json` → `mcpServers` |
| OpenCode | `~/.config/opencode` | `opencode.json` → `mcp.servers`，类型 `remote` |
| Antigravity | `~/.gemini/config` | `mcp_config.json` → `mcpServers`，读取时兼容 `serverUrl` |
| Claude Code | `~/.claude` | 配置文件例外，使用 `~/.claude.json` → `mcpServers`，类型 `http` |

技能均位于对应根目录的 `skills/social-library/SKILL.md`。Codex、Pi 分别支持绝对路径 `CODEX_HOME` 和 `PI_CODING_AGENT_DIR`。OpenCode 优先使用 `$XDG_CONFIG_HOME/opencode`；若标准目录不存在而 `~/.opencode` 存在，则使用后者。只有 `opencode.jsonc` 时不自动覆盖，需先将配置合并为标准 JSON。

## 检测、写入与移除

- `harness_status` 只读检查安装位置、访问配置与技能内容。可执行文件或已有配置目录可用于检测安装状态。未安装、未配置、已同步、需更新和错误分别显示。改了端口、令牌或内置技能后需重新同步。
- `sync_harness` 更新单个客户端；`sync_all_harnesses` 只处理已检测且未配置或需更新的项。每项单独报告结果，单项失败不撤销其他客户端的成功写入。
- `remove_harness` 移除本服务条目和配套技能，不删除客户端的其他服务。服务配置无效时仍可移除。不要把个人笔记写进程序管理的技能文件。

[路径解析与更新](../../social-dao/src/repositories/harness/mod.rs)和[格式适配](../../social-dao/src/repositories/harness/config.rs)分开处理。操作在进程内串行执行；[文件写入](../../social-dao/src/repositories/harness/files.rs)检查路径和已有内容，按需备份并替换文件。配置已改但技能写入失败时尝试恢复；恢复失败则需核对同目录备份。配置和 `.social-workspace.bak` 都可能含令牌，不应上传、粘贴到日志或附在问题报告中。

[服务测试](../../social-service/src/services/harness/tests.rs)使用隔离目录。排查问题先看程序显示的实际路径和状态，再核对接口是否启动，最后检查客户端是否重载；不要用实际用户配置做写入测试。
