import json
from datetime import datetime, timedelta, timezone

from app import AppTest


class TestSettings(AppTest):
    def test_sync_settings_validate_and_reload_saved_values(self):
        seconds = "单篇文章同步超时时间（秒）"
        size = "单个视频同步最大磁盘空间（MiB）"
        with self.observe("sync_settings") as loaded:
            self.click_prefix("系统设置")
        self.assertEqual(loaded.data, {"articleTimeoutSeconds": 240, "videoMaxMiB": 32})
        self.assertEqual((self.value(seconds), self.value(size)), ("240", "32"))
        self.assertFalse(self._find('保存', 'button'))
        self.fill(seconds, "0")
        self.wait_text('修改未保存')
        self.assertEqual(list(self.home.glob('.tmp*/sync.json')), [])

        with self.observe("update_sync_settings") as timeout:
            self.fill(seconds, "310")
        self.assertEqual(timeout.data, {"articleTimeoutSeconds": 310, "videoMaxMiB": 32})
        with self.observe("update_sync_settings") as saved:
            self._js('''
                const size = document.querySelectorAll('.sync-settings input')[1]
                size.focus()
                size.value = '64'
                size.dispatchEvent(new Event('input', {bubbles: true}))
            ''')
        self.assertTrue(saved.ok, saved.error)
        self.assertEqual(saved.data, {"articleTimeoutSeconds": 310, "videoMaxMiB": 64})
        self._js('location.reload()')
        self._wait('重新打开应用', lambda: not self._find(seconds, 'input'))
        with self.observe("sync_settings") as reloaded:
            self.click_prefix("系统设置")
        self.assertEqual(reloaded.data, saved.data)
        self.assertEqual((self.value(seconds), self.value(size)), ("310", "64"))

    def test_save_local_url(self):
        url = "http://127.0.0.1:19873"
        self.click_prefix("采集任务")
        self.click("采集配置")
        self.assertFalse(self._js('return !!document.querySelector("dialog[open]")'))
        self.assertNotEqual(self.value("日常浏览器地址"), url)
        self.fill("日常浏览器地址", url)

        with self.observe("save_collection_settings") as saved:
            self.click("保存配置")
        self.assertEqual(saved.args["settings"]["localUrl"], url)
        self.assertTrue(saved.ok, saved.error)
        self.wait_text("配置已保存并生效")

        self.click("当前任务")
        with self.observe("collection_settings") as loaded:
            self.click("采集配置")
        self.assertTrue(loaded.ok, loaded.error)
        self.assertEqual(loaded.data["settings"]["localUrl"], url)
        self.assertEqual(self.value("日常浏览器地址"), url)
        self.screenshot("settings-open")

    def post_select_value(self, label):
        control = self._wait(label, lambda: self._find(label, 'button[role="combobox"]'))
        return self._js('return arguments[0].textContent.trim()', control)

    def select_post_option(self, label, option):
        self.click(label)
        row = self._wait(option, lambda: self._find(option, '[role="option"]'))
        self._call(f'/element/{row["element-6066-11e4-a52e-4f735466cecf"]}/click', {})
        self.assertEqual(self.post_select_value(label), option)

    def test_short_post_batch_size_unit_and_collector_save_and_reload(self):
        size, unit, collector = "每次采集人数", "短文时间单位", "采集器"
        self.click_prefix("采集任务")
        self.click("采集配置")
        self.assertEqual(self.value(size), "20")
        self.assertEqual(self.post_select_value(unit), "小时")
        self.assertEqual(self.post_select_value(collector), "FxEmbed")
        for invalid in ("", "0", "1.5", "4294967296"):
            self.fill(size, invalid)
            self.click("保存配置")
            self.assertEqual(self.alert(), "短文每次采集人数须为正整数")
        self.fill(size, "7")
        self.select_post_option(collector, "XBrowser")
        self.click("放弃修改")
        self.assertEqual(self.value(size), "20")
        self.assertEqual(self.post_select_value(collector), "FxEmbed")

        self.fill(size, "7")
        self.fill("短文采集间隔", "15")
        self.click(unit)
        trigger = self._find(unit, 'button[role="combobox"]')
        element = trigger['element-6066-11e4-a52e-4f735466cecf']
        self.assertEqual(self._js('''
            const menu = document.getElementById(arguments[0].getAttribute('aria-controls'));
            return [...menu.querySelectorAll('[role="option"]')]
                .map(row => [row.title, row.getAttribute('aria-selected')]);
        ''', trigger), [["分钟", "false"], ["小时", "true"]])
        self._call('/execute/async', {
            'script': 'requestAnimationFrame(() => requestAnimationFrame(() => arguments[0](true)))',
            'args': [],
        })
        self.screenshot("short-post-unit-open")
        self._call(f'/element/{element}/value', {'text': '\ue00c'})  # Escape closes without changing.
        self.assertEqual(self._js('''
            const button = arguments[0];
            return [button === document.activeElement, button.getAttribute('aria-expanded')];
        ''', trigger), [True, 'false'])
        self.assertEqual(self.post_select_value(unit), "小时")
        self._call(f'/element/{element}/value', {'text': '\ue015\ue013\ue007'})  # Down, Up, Enter.
        self.assertEqual(self.post_select_value(unit), "分钟")
        self.select_post_option(collector, "XBrowser")
        self.wait_text("有未保存的修改")
        with self.observe("save_collection_settings") as saved:
            self.click("保存配置")
        self.assertTrue(saved.ok, saved.error)
        post = {
            "enabled": False, "interval": 15, "unit": "minutes", "collector": "xbrowser",
            "batchSize": 7,
        }
        self.assertEqual(saved.args["plan"]["post"], post)
        self.wait_text("配置已保存并生效")
        self.click("当前任务")
        with self.observe("collection_settings") as loaded:
            self.click("采集配置")
        self.assertTrue(loaded.ok, loaded.error)
        self.assertEqual(loaded.data["plan"]["post"], post)
        self.assertEqual(self.value(size), "7")
        self.assertEqual(self.value("短文采集间隔"), "15")
        self.assertEqual(self.post_select_value(unit), "分钟")
        self.assertEqual(self.post_select_value(collector), "XBrowser")
        self.screenshot("short-post-settings-saved")

    def test_scheduled_post_history_without_browser_or_manual_dispatch(self):
        self.click_prefix("采集任务")
        self.click("采集配置")
        self.click("启用短文定时采集")
        self.click("保存配置")
        self.wait_text("配置已保存并生效")
        # Only move the test sandbox's clock boundary. The empty roster avoids real HTTP.
        config, = self.home.glob('.tmp*/browser.json')
        settings = json.loads(config.read_text())
        schedule = settings["schedule"]
        self.assertFalse(schedule["enabled"])
        schedule["post_through"] = (datetime.now(timezone.utc) - timedelta(hours=1)).isoformat()
        updated = config.with_suffix('.tmp')
        updated.write_text(json.dumps(settings))
        updated.replace(config)
        self.click("历史记录")
        self.wait_text("采集短文", "入库 0 条")
        with self.observe("short_post_details") as details:
            self.click("查看详情")
        self.assertEqual(details.data, [])
        self.wait_text("任务详情 · 采集短文", "计划区间")
        self.assertNotIn("重试本轮", self.page_text())

    def test_collection_scope(self):
        self.click_prefix("采集任务")
        self.click("采集配置")
        self.wait_text("采集范围", "长文", "短文")

        def options():
            return self._js('''
                return [...document.querySelectorAll('[aria-label="采集范围"] input[type=checkbox]')]
                    .map(el => [el.labels[0].innerText.trim(), el.value, el.checked, el.disabled])
            ''')

        def toggle(key):
            self._js('document.querySelector(`#section-x input[type=checkbox][value="${arguments[0]}"]`).click()', key)

        both = [["长文", "Articles", True, False], ["短文", "post", True, False]]
        post_only = [["长文", "Articles", False, False], ["短文", "post", True, True]]
        self.assertEqual(options(), both)
        self.assertTrue(self._js('''
            const boxes = document.querySelectorAll('#section-x input[type=checkbox]');
            return boxes.length === 2 && [...boxes].every(box => {
                const style = getComputedStyle(box);
                return style.width === '14px' && style.height === '14px'
                    && style.backgroundImage.includes('data:image/svg+xml');
            });
        '''))
        toggle("post")
        self.assertEqual(options(), [["长文", "Articles", True, True], ["短文", "post", False, False]])
        self.click("放弃修改")
        self.assertEqual(options(), both)
        toggle("Articles")
        self.assertEqual(options(), post_only)
        with self.observe("save_collection_settings") as saved:
            self.click("保存配置")
        self.assertTrue(saved.ok, saved.error)
        self.assertEqual(saved.args["plan"]["scope"], ["post"])
        self.wait_text("配置已保存并生效")
        self.click("当前任务")
        with self.observe("collection_settings") as loaded:
            self.click("采集配置")
        self.assertTrue(loaded.ok, loaded.error)
        self.assertEqual(loaded.data["plan"]["scope"], ["post"])
        self.assertEqual(options(), post_only)

        self.click("当前任务")
        self.click("＋ 发起采集")
        self.wait_text("按作者采集", "粘贴链接", "长文采集时间", "短文采集时间")

        def manual_options():
            return self._js('''
                return [...document.querySelectorAll('#collect-authors-panel input[type=checkbox]')]
                    .map(el => [el.value, el.checked])
            ''')

        # A short-only timer does not dictate the manual defaults or choices.
        self.assertEqual(manual_options(), [["Articles", True], ["post", False]])
        self._js('''document.querySelector('#collect-authors-panel input[value="post"]').click()''')
        self.assertEqual(manual_options(), [["Articles", True], ["post", True]])
        self.choose("手动指定")
        self.assertEqual(self.value("搜索关注名单中的作者"), "")
        self.click("取消")
        self.click("＋ 发起采集")
        self.assertEqual(manual_options(), [["Articles", True], ["post", False]])

        self.click("粘贴链接")
        self.fill("原帖链接", "https://example.com/someone/status/707")
        with self.observe("collect_content") as collected:
            self.click("开始采集")
        self.assertFalse(collected.ok)
        self.assertEqual(collected.args["request"], {"mode": "link", "url": "https://example.com/someone/status/707"})
        self.wait_text("不是 X 原帖地址")
        self.wait_hidden("已归入历史记录")

    def test_independent_timers_keep_switches_and_settings_outside_scope(self):
        self.click_prefix("采集任务")
        self.click("采集配置")
        self.wait_text("推特采集", "采集范围", "长文采集", "短文采集")

        def scope(key):
            self._js('document.querySelector(`#section-x input[type=checkbox][value="${arguments[0]}"]`).click()', key)

        def switch(kind):
            return self._js('''
                const el = document.querySelector(`button[aria-label="启用${arguments[0]}定时采集"]`)
                return [el.disabled, el.getAttribute("aria-checked"), el.classList.contains('on')]
            ''', kind)

        self.assertEqual(switch("短文")[:3], [False, "false", False])
        self.assertEqual(self.value("短文采集间隔"), "1")
        self.assertEqual(switch("长文")[:3], [False, "false", False])
        self.click("＋ 添加时间")
        self.click("确定")
        self.wait_hidden("每天执行")
        self.click("启用长文定时采集")
        self.click("启用短文定时采集")
        self.fill("短文采集间隔", "15")
        self.select_post_option("短文时间单位", "分钟")
        article, post = switch("长文"), switch("短文")
        self.assertEqual(article[:3], [False, "true", True])
        self.assertEqual(post[:3], [False, "true", True])
        self.assertEqual(self.value("短文采集间隔"), "15")
        # Wait for WebKit to paint the changed interval and dismiss the dropdown.
        self._call('/execute/async', {
            'script': 'requestAnimationFrame(() => requestAnimationFrame(() => arguments[0](true)))',
            'args': [],
        })
        self.screenshot("timers-enabled")
        scope("Articles")
        self.assertEqual(switch("长文"), [True, *article[1:]])
        self.assertEqual(switch("短文"), post)
        scope("Articles")
        scope("post")
        self.assertEqual(switch("长文"), article)
        self.assertEqual(switch("短文"), [True, *post[1:]])
        with self.observe("save_collection_settings") as saved:
            self.click("保存配置")
        self.assertTrue(saved.ok, saved.error)
        plan = saved.args["plan"]
        self.assertEqual(plan["scope"], ["Articles"])
        self.assertTrue(plan["enabled"])
        self.assertEqual(len(plan["times"]), 1)
        self.assertEqual(plan["post"], {
            "enabled": True, "interval": 15, "unit": "minutes", "collector": "fxembed",
            "batchSize": 20,
        })
        self.wait_text("配置已保存并生效")
        self.click("当前任务")
        self.wait_text("下次长文")
        self.wait_hidden("短文：每隔")
        with self.observe("collection_settings") as loaded:
            self.click("采集配置")
        self.assertTrue(loaded.ok, loaded.error)
        self.assertEqual(loaded.data["plan"], plan)
        self.click("启用长文定时采集")
        self.wait_text(plan["times"][0], "＋ 添加时间")
        self.wait_hidden("每天执行")
        self.click("修改长文时间 " + plan["times"][0])
        self.click("取消编辑")
        self.assertEqual(switch("短文"), [True, *post[1:]])
        scope("post")
        self.assertEqual(switch("短文"), post)
        self.fill("短文采集间隔", "22")
        self.click("放弃修改")
        self.assertEqual(self.value("短文采集间隔"), "15")
        self.assertEqual(switch("短文"), [True, *post[1:]])

    def test_reject_invalid_url(self):
        self.click_prefix("采集任务")
        self.click("采集配置")
        self.assertFalse(self._js('return !!document.querySelector("dialog[open]")'))
        original = self.value("日常浏览器地址")
        self.fill("日常浏览器地址", "invalid")
        with self.observe("save_collection_settings") as saved:
            self.click("保存配置")
        self.assertEqual(saved.args["settings"]["localUrl"], "invalid")
        self.assertFalse(saved.ok)
        self.assertIn("本机 CDP 地址", saved.error)
        self.assertEqual(self.alert(), '请检查浏览器地址')
        self.assertEqual(self._js('return document.querySelector("#config-feedback").title'), saved.error)
        self.click("放弃修改")
        self.assertEqual(self.value("日常浏览器地址"), original)

    def test_follows_and_task_configure_use_main_pane(self):
        self.assertFalse(self._js('return [...document.querySelectorAll("select")].some(el => el.checkVisibility())'))
        self.assertEqual(self._js('''
            return [...document.querySelectorAll('main header button, main header input')]
                .filter(el => el.getClientRects().length)
                .map(el => [el.getAttribute('role'), el.textContent.trim()]);
        '''), [['tab', '长文'], ['tab', '短文']])
        self.screenshot("library-open")

        self.click_prefix("关注管理")
        self.assertFalse(self._js('return !!document.querySelector("dialog[open]")'))
        self.wait_text("本地关注名单", "＋ 添加关注")
        self.screenshot("follows-open")

        self.click_prefix("采集任务")
        self.wait_text("当前任务", "历史记录", "采集配置", "当前没有正在运行的采集任务", "＋ 发起采集")
        self.assertEqual(self._js('return document.querySelectorAll(".task-tabs button").length'), 3)
        self.screenshot("tasks-open")

        self.click("＋ 发起采集")
        self.wait_text("全部已启用", "手动指定", "按作者采集", "粘贴链接", "开始采集")
        self.screenshot("collect-modal")
        self.click("取消")
        self.wait_hidden("开始采集")

        self.click("历史记录")
        self.wait_text("全部任务类型", "全部触发方式", "执行日期")
        self.click("触发方式")
        self.wait_text("手动", "重试", "定时")
        self.assertEqual(self._js('return document.querySelectorAll("[role=listbox]").length'), 1)
        self.screenshot("history-dropdown")
        self._js('document.querySelectorAll("[role=option]")[1].click()')
        self.assertEqual(self._js('return document.querySelectorAll("[role=listbox]").length'), 0)
        self.wait_text("手动", "清空筛选")

        self.click("采集配置")
        self.assertFalse(self._js('return !!document.querySelector("dialog[open]")'))
        self.wait_text("浏览器连接", "推特采集", "采集范围", "长文采集", "短文采集")
