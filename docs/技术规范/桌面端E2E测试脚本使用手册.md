# 桌面端 E2E 测试脚本使用手册（P1-02）

**状态：Ubuntu 已接入，独立运行，不包含在 `npm run check` 中。** 可直接参考[采集配置用例](../../desktop/tests/e2e/test_settings.py)，公共方法见 [app.py](../../desktop/tests/e2e/app.py)。

E2E 指从用户操作页面开始，一直验证到真实后端和最终页面结果。业务开发者通常只需在 `desktop/tests/e2e/` 新增一个 `test_*.py` 文件。**不用注册、不改 `package.json`、不手工启动应用、不准备日常数据。**

## 1. 先判断要测什么

| 你要回答的问题 | 做法 |
| --- | --- |
| 实际页面是否与用户审核通过的设计一致？ | 脚本到达指定状态并截图，大模型对照设计稿验收。截图成功不等于设计通过。 |
| 点击保存后是否真的保存？ | 操作表单，核对真实请求和业务结果，重新打开并核对读回值。 |
| 查询是否正确？ | 自建能区分各个条件的数据，检查请求、返回集合及显示集合。 |
| 某段 Rust 计算逻辑是否正确？ | 写 Rust 测试，不在这里重复验证所有算法分支。 |

先从已确认的需求中写下“输入 → 操作 → 正确结果”。不要把当前页面碰巧显示的内容当成正确答案。需求没定的地方先确认。

## 2. 第一次运行

以下命令在 Ubuntu 终端执行。先进入仓库根目录，再执行：

```bash
cd app/desktop
npm run                  # 列表里应当有 test:e2e
npm run test:e2e -- test_settings.TestSettings.test_save_local_url
```

如果列表没有 `test:e2e`，先核对当前目录和分支。入口会自动分配本机空闲端口并构建当前调试程序，启动自己的 Vite 服务、虚拟桌面和驱动，不复用已打开的程序。首次编译可能较慢。

运行条件：按[桌面工程说明](../../desktop/README.md)准备 Node、Rust、Tauri 和项目依赖；另需 Python 3.11 或更高版本、`xvfb-run`、`xauth` 和与本机 WebKitGTK 匹配的 `WebKitWebDriver`。Ubuntu 上后三者对应 `xvfb`、`xauth`、`webkit2gtk-driver` 软件包。业务脚本使用 Python 标准库 `unittest`，不用安装第三方测试框架。`test_local_video` 还需要 `ffmpeg`、`gstreamer1.0-plugins-good` 和 `gstreamer1.0-libav`，用于生成和播放临时 WebM、MP4；托盘回归还使用 `dbus-daemon`、`python3-gi` 和 `xwininfo`（`x11-utils`），接入独立会话总线，不操作当前桌面的托盘。在线缺件播放用 WebView 把已校验的 CDN 地址映射到本机模拟 HTTP 响应，覆盖首次点击前无请求、失败/重播及播放清理，不访问 X。

```bash
# 有系统安装权限时，缺哪些装哪些
sudo apt install xvfb xauth webkit2gtk-driver
```

若已有 Xvfb 和 xauth、只缺驱动且无系统安装权限，可在 `desktop/` 执行以下命令。入口优先查找 PATH，其次使用这个本地副本。系统更新 WebKitGTK 后应同步更新驱动。

```bash
mkdir -p .local/e2e-tools
(cd .local/e2e-tools && apt download webkit2gtk-driver && dpkg-deb -x webkit2gtk-driver_*.deb .)
```

## 3. 新增脚本：只做三步

### 第一步：选文件名

```text
desktop/tests/e2e/
├── app.py             公共能力，业务脚本只导入，不复制
├── test_settings.py   采集配置
└── test_history.py    任务历史（示例文件名，按需新增）
```

同一个页面已有文件就加方法，没有才建文件。首版所有业务脚本直接放在这一层，不建子目录。文件名用小写英文和下划线，以 `test_` 开头，以 `.py` 结尾。不要用 `test-settings.py`、`settings_test.py` 或 `测试.py`。

### 第二步：复制示例并改成你的业务

以下是 `desktop/tests/e2e/test_settings.py` 中的保存用例。它只保存配置，不点击“测试连接”，不要求本机有浏览器服务。

```python
from app import AppTest


class TestSettings(AppTest):
    def test_save_local_url(self):
        # 1. 给定一个与初始值不同的固定输入。
        url = "http://127.0.0.1:19873"
        self.click("采集配置")
        self.assertNotEqual(self.value("日常浏览器 CDP 地址"), url)
        self.fill("日常浏览器 CDP 地址", url)

        # 2. 先开始观察，再点按钮，避免漏掉很快返回的请求。
        with self.observe("save_collection_settings") as saved:
            self.click("保存配置")

        # 3. 核对本次请求和真实后端的业务结果。
        self.assertEqual(saved.args["settings"]["localUrl"], url)
        self.assertTrue(saved.ok, saved.error)
        self.wait_hidden("保存配置")

        # 4. 重新打开，核对后端读回值和用户看见的值。
        with self.observe("collection_settings") as loaded:
            self.click("采集配置")
        self.assertTrue(loaded.ok, loaded.error)
        self.assertEqual(loaded.data["settings"]["localUrl"], url)
        self.assertEqual(self.value("日常浏览器 CDP 地址"), url)
        self.screenshot("settings-open")
```

改写时逐一替换：类名、方法名、固定输入、控件名称、实际命令名、字段和期望结果。页面上的“保存配置”是按钮名称，`save_collection_settings` 是后端命令名，两者不要混用。

- 类名以 `Test` 开头，继承 `AppTest`；方法以 `test_` 开头，只接收 `self`，用四个空格缩进。同一类中不能重名，否则后一个会覆盖前一个。
- 控件名看实际页面的按钮文字、关联标签或 `aria-label`。命令名、参数和返回字段查[生成的接口定义](../../desktop/src/api/generated/commands.ts)，业务成功或失败的含义以[桌面程序 DTO 执行标准](桌面程序DTO执行标准.md)和实际契约为准。不得手改生成文件。
- 测试动作写在方法里。不要在文件顶层启动程序、写数据库、执行测试或调用 `unittest.main()`。不覆盖公共初始化和清理方法。

### 第三步：依次运行单条、单文件、全部

以下三条命令都在 `desktop/` 下执行。`--` 后面是 Python 测试名称，不写路径，不带 `.py`。

```bash
npm run test:e2e -- test_settings.TestSettings.test_save_local_url
npm run test:e2e -- test_settings
npm run test:e2e
```

**接入成功的依据**：第一次输出包含目标方法且显示 `Ran 1 test` 和 `OK`；最后一次全量输出也能找到该方法且结果为 `ok`。只看到总结果 `OK` 不能证明新脚本被发现。`Ran 0 tests`、`skipped`、`expected failure` 都不能算该用例通过。

建议新增脚本时临时把一个预期值改错，确认单条运行确实失败，并指出预期值和实际值。立刻恢复正确值再运行。不要提交故意写错的版本。

## 4. 公共能力约定

以下方法由 `app.py` 提供。业务脚本不直接调用 WebDriver，也不自己管理进程和数据库。

| 写法 | 含义 |
| --- | --- |
| `self.click("保存配置")` | 等待唯一可见、可用的对应按钮并点击。找不到或匹配多个时明确失败。 |
| `self.fill("字段名", "新值")` | 替换内容，触发页面正常输入事件，确认输入框当前值。不能直接修改 Vue 状态。 |
| `self.value("字段名")` | 等待字段可见，返回当前值，不返回占位文字。 |
| `self.alert()` | 等待可见的 `role="alert"` 错误提示并返回文字。 |
| `self.wait_hidden("保存配置")` | 等待指定控件不再可见。 |
| `with self.observe("命令名") as result:` | 在动作前开始监听指定 JSON 命令，退出时等到首个响应；截至读取响应时未调用、调用多次或超时均失败。不支持嵌套、二进制或进度事件。 |
| `result.args` / `result.ok` / `result.data` / `result.error` | 本次实际参数、业务是否成功、成功数据、失败说明。公共层按项目契约解析；不能把请求已发送当作成功。 |
| `self.screenshot("settings-open")` | 保存当前应用页面 PNG，返回并打印文件路径。文件名含用例名及状态名，保存在 `desktop/.local/e2e-screenshots/`，同名截图下次运行覆盖。 |

断言直接使用 `unittest`：`assertEqual(实际, 预期)` 比较值及顺序，`assertCountEqual(实际, 预期)` 忽略顺序但保留重复次数，`assertFalse(result.ok, ...)` 验证预期业务失败。不要用 `print` 代替断言。业务失败用例还要核对失败原因及不得产生的副作用。

等待以实际状态为准，例如等待请求返回、对话框关闭、目标列表刷新。公共层必须有超时并指出等待对象。不要写 `sleep(3)`，也不要使用 `except: pass` 或失败后无条件重试。

## 5. 查询脚本如何准备数据

示例需求：按“任务类型”和“状态”同时筛选。以下为测试设计，**不是对现有页面 IPC 形态的假设**。

| 自建标识 | 类型 | 状态 | 输入“互动数据更新 + 成功”后是否应出现 |
| --- | --- | --- | --- |
| A | 互动数据更新 | 成功 | 是 |
| B | 互动数据更新 | 失败 | 否，只满足类型 |
| C | 文章采集 | 成功 | 否，只满足状态 |
| D | 文章采集 | 失败 | 否，都不满足 |

1. 每条用例从独立空库开始。由本用例准备 A、B、C、D，保留实际创建的标识，不假定数据库 ID 从 1 开始。可通过正常页面创建；需要批量准备时使用仅写入本次临时库的业务数据准备函数，不为此新增生产 IPC。
2. 通过页面选条件、点击查询。若需求规定后端筛选，观察查询命令，核对两个参数、业务成功、返回标识和总数，再核对页面。不能用后端返回值反过来生成预期答案。
3. 预期只有 A；用 `self.assertCountEqual(actual_ids, [a_id])`，不要只断言“包含 A”或“共 1 条”。清空条件后应恢复四条。若需求规定排序，用 `assertEqual` 比较完整有序列表。
4. 如果实际接口是全量读取、前端筛选，就分别验证读取结果和页面筛选结果，不能虚构查询参数。若需求明确要求后端筛选而实现没有发送条件，应报告不符合需求，不能降低验收标准。

**严禁**读取日常库、开发库或已有快照；不得为适应存量数据而删除记录、过滤内置作者或根据现有记录数调整预期。

## 6. 需要设计验收时怎么截图

在页面加载完成并进入设计稿对应状态后调用，例如在采集配置示例第一次打开表单、读取字段后增加：

```python
self.screenshot("settings-open")
```

提交验收时提供审核通过的设计稿路径、截图路径、窗口尺寸、缩放比例和页面状态。大模型在相同条件下检查布局、文字、样式和控件，按“位置 / 设计 / 实际”列出差异。缺设计稿或状态不一致时标记未验证。不要把图像比对写成业务断言，不把截图或临时库提交到 Git。

## 7. 常见问题

| 现象 | 先检查什么 |
| --- | --- |
| `Missing script: test:e2e` | 是否在 `desktop/`，当前版本是否已接入入口。 |
| `No module named ...` | 参数是否误带路径或 `.py`；文件是否在 `tests/e2e/` 顶层；导入是否为 `from app import AppTest`。 |
| 新用例没出现在输出里 | 文件和方法的 `test_` 前缀、缩进、继承关系、是否重名。 |
| 找不到按钮或匹配多个 | 当前页面、弹窗、可访问名称是否正确。不要改成点击第几个按钮。 |
| 点击后没有观察到请求 | 是否先观察后点击；表单校验是否阻止提交；命令名和设计是否一致。 |
| 单条通过、全量失败 | 检查用例是否共享数据、进程或文件，是否依赖执行顺序。不要固定执行顺序来掩盖问题。 |
| 隔离失败、端口占用或启动失败 | 停止并报告。不要复用已打开的日常程序、清空现有数据库或强杀未知进程。 |

## 8. 公共入口的实现与验收（维护者）

- npm 入口转发测试名称；以 `tests/e2e/` 为 Python 工作目录，使用 `unittest` 的默认发现和按名称运行能力。无参数发现 `test_*.py`，有参数按模块、类或方法运行。输出详细用例名。禁止维护业务脚本注册表。
- 公共入口负责准备当前代码对应的程序和前端。每条用例启动独立应用并设置临时 HOME、TMPDIR 和 XDG 目录。程序收到 `--runtime=test` 时（`TAURI_WEBVIEW_AUTOMATION=true` 仅开启窗口自动化），在选择主库或 worktree 数据路径前创建独立临时库，创建失败直接退出。结束或失败都清理本次创建的资源。不得仅依赖 `XDG_DATA_HOME`。
- 真实页面 → 真实 IPC → Rust 后端。[测试专用 Vite 服务](../../desktop/tests/e2e/server.mjs)仅在监听期间记录指定命令的 JSON 参数和响应，转发原始调用，不修改生成文件或生产接口。不得把凭据、完整业务正文或无关个人信息写入日志。
- 无测试、执行异常、断言失败、清理失败返回非零。用第三节示例验证单条、单文件和全部执行；另验证故意错误能失败、失败后可重跑、日常库和开发库不变。检查截图可用于人工或模型比对。
- `npm run test:e2e` 独立执行，暂不加入 `npm run check`。两者结果分开报告。
