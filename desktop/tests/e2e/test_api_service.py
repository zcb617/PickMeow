import json
import socket
from pathlib import Path
from urllib.request import Request

from app import AppTest, LOCAL


class TestApiService(AppTest):
    def _api_sidebar(self):
        return self._js('''return [...document.querySelectorAll('aside .side button')]
            .find(button => button.textContent.trim().startsWith('接口服务'))?.innerText''')

    def _overview(self):
        return self._call('/execute/async', {'args': [], 'script': '''
            const done = arguments[0];
            window.__TAURI_INTERNALS__.invoke('harness_status').then(result => done(result.data))
        '''})

    def _reload(self):
        self._js('window.e2eBeforeReload = true; location.reload()')
        self._wait('前端重新启动', lambda: self._js('''return !window.e2eBeforeReload &&
            !!document.querySelector('#app[data-v-app]') && !!document.querySelector('.harness .client')'''))

    def _prepare_outdated(self, *, ready=True, running=True):
        for client in ['.codex', '.pi/agent', '.gemini', '.config/opencode', '.claude']:
            (self.home / client).mkdir(parents=True, exist_ok=True)
        self.click_prefix('接口服务')
        self.click('随机生成')
        if running:
            with socket.socket() as sock:
                sock.bind(('127.0.0.1', 0))
                port = sock.getsockname()[1]
            self.fill('监听 IP', '127.0.0.1')
            self.fill('监听端口', str(port))
            self.click('启用接口服务')
        self.click('保存配置')
        self.wait_text('代理接入')
        paths = []
        for name in ['Pi', 'Antigravity']:
            with self.observe('sync_harness') as result:
                self.click('同步 ' + name)
            self.assertTrue(result.ok, result.error)
            self.assertEqual(result.data['status'], 'synced')
            paths.append(result.data['skillPath'])
        if not ready:
            if running:
                self.click('启用接口服务')
            self.fill('访问 Token', '')
            self.click('保存配置')
        for path in paths:
            Path(path).write_text('outdated test skill')
        self._reload()
        self.wait_text('代理配置有更新')
        self._wait('启动引导窗打开', lambda: self._js('''
            return !!document.querySelector('.harness-update-dialog[open]')'''))

    def _track_syncs(self, *, delay=False):
        self._js('''
            const delay = arguments[0];
            window.harnessCalls = [];
            // Reuse the runner's real-IPC observer instead of replacing read-only Tauri methods.
            let holdNext = 0;
            const pending = {command: 'sync_harness', count: 0};
            Object.defineProperty(pending, 'args', {set(args) {
                window.harnessCalls.push(['sync_harness', args]);
                holdNext = delay ? 2 : 0;
            }});
            window.e2eObservation = pending;
            if (delay) {
                // Hold only this sync's success/error response; the backend still does the real write.
                const callbacks = window.__TAURI_INTERNALS__.callbacks;
                const set = callbacks.set.bind(callbacks);
                callbacks.set = (id, callback) => {
                    if (!holdNext) return set(id, callback);
                    holdNext--;
                    return set(id, value => {
                        window.releaseHarness = () => {
                            delete window.releaseHarness;
                            callback(value);
                        };
                    });
                };
            }
        ''', delay)

    def _release_sync(self):
        self._wait('真实同步响应已返回', lambda: self._js('return typeof window.releaseHarness === "function"'))
        self._js('window.releaseHarness()')

    def _assert_sidebar_layout(self):
        self.assertTrue(self._js('''
            const button = [...document.querySelectorAll('aside .side button')]
                .find(button => button.textContent.trim().startsWith('接口服务'));
            const status = button.querySelector('.side-status');
            const rect = button.getBoundingClientRect();
            const range = document.createRange();
            range.selectNodeContents(button);
            return status && status.getBoundingClientRect().right <= rect.right &&
                button.scrollWidth <= button.clientWidth &&
                [...range.getClientRects()].every(r => r.top >= rect.top && r.bottom <= rect.bottom) &&
                status.querySelector('.status-dot')?.getAttribute('aria-hidden') === 'true';
        '''))

    def test_startup_updates_only_connected_outdated_harnesses(self):
        self._prepare_outdated()
        self.assertIn('需更新', self._api_sidebar())
        self.assertEqual(self._js('''return [...document.querySelectorAll('.harness-update-dialog li strong')]
            .map(name => name.textContent)'''), ['Pi', 'Antigravity'])
        self._assert_sidebar_layout()
        self.screenshot('startup-prompt')
        self.resize_window(860, 720)
        self._assert_sidebar_layout()
        self.screenshot('startup-prompt-narrow')
        untouched = [self.home / path for path in ['.codex', '.config/opencode', '.claude']]
        before = [[str(path.relative_to(root)) for path in root.rglob('*')] for root in untouched]
        self._track_syncs()
        self.click('立即更新已接入代理')
        self.wait_text('已更新 2 个代理配置（Pi、Antigravity）')
        self.assertEqual(self._js('return window.harnessCalls'), [
            ['sync_harness', {'harness': 'pi'}],
            ['sync_harness', {'harness': 'antigravity'}],
        ])
        self.assertEqual([[str(path.relative_to(root)) for path in root.rglob('*')]
                          for root in untouched], before)
        self.assertEqual([item['status'] for item in self._overview()['items']],
                         ['not_configured', 'synced', 'not_configured', 'synced', 'not_configured'])
        self.assertNotIn('需更新', self._api_sidebar())
        self.assertIn('运行中', self._api_sidebar())
        self.screenshot('updated-success')
        self.click('知道了')
        self.assertFalse(self._js('return !!document.querySelector("dialog[open]")'))

    def test_later_keeps_badge_without_repeating_same_version_prompt(self):
        self._prepare_outdated()
        self.click('稍后再说')
        version = self._js('return localStorage.getItem("harness.updatePrompt.dismissedVersion")')
        self.assertTrue(version)
        self._reload()
        self._wait('仍提示代理更新', lambda: '需更新' in (self._api_sidebar() or ''))
        self.assertFalse(self._js('return !!document.querySelector("dialog[open]")'))
        self.assertEqual(self._js('return localStorage.getItem("harness.updatePrompt.dismissedVersion")'), version)
        # A previous product version must not suppress this version's prompt.
        self._js('localStorage.setItem("harness.updatePrompt.dismissedVersion", "older-version")')
        self._reload()
        self.wait_text('代理配置有更新')
        self.click('前往接口服务')
        self.wait_text('代理接入')
        self.assertEqual(self._js('return localStorage.getItem("harness.updatePrompt.dismissedVersion")'), version)
        self.assertTrue(self._js('''return [...document.querySelectorAll('aside button')]
            .find(button => button.textContent.trim().startsWith('接口服务')).getAttribute('aria-pressed') === 'true' '''))

    def test_startup_without_valid_token(self):
        self._prepare_outdated(ready=False, running=False)
        self.wait_text('接口服务尚未保存有效的访问 Token（至少 16 位）')
        self.assertFalse(self._find('立即更新已接入代理', 'button'))
        self.assertTrue(self._find('前往接口服务', 'button', True))
        self.screenshot('not-ready')
        dialog = self._js('return document.querySelector(".harness-update-dialog")')
        element = dialog['element-6066-11e4-a52e-4f735466cecf']
        self._call(f'/element/{element}/value', {'text': '\ue00c'})
        self.assertFalse(self._js('return !!document.querySelector("dialog[open]")'))
        self.assertTrue(self._js('return localStorage.getItem("harness.updatePrompt.dismissedVersion")'))
        self.assertIn('需更新', self._api_sidebar())

    def test_partial_failure_retries_only_failed_item_and_blocks_escape(self):
        self._prepare_outdated()
        pi = self.home / '.pi/agent/mcp.json'
        original = pi.read_text()
        pi.write_text('{broken json')
        self._track_syncs(delay=True)
        self.click('立即更新已接入代理')
        self._wait('逐项同步开始', lambda: self._js('return window.harnessCalls.length') == 1)
        self.assertTrue(self._js('''
            const dialog = document.querySelector('.harness-update-dialog');
            return !dialog.dispatchEvent(new Event('cancel', {cancelable:true})) && dialog.open &&
                [...dialog.querySelectorAll('button')].every(button => button.disabled);
        '''))
        self._release_sync()
        self._wait('继续同步第二项', lambda: self._js('return window.harnessCalls.length') == 2)
        self._release_sync()
        self.wait_text('已更新 1 个，1 个未完成', '重试失败项')
        self.assertEqual(self._js('''return [...document.querySelectorAll('.harness-update-dialog li strong')]
            .map(name => name.textContent)'''), ['Pi'])
        self.assertTrue(self._js('return !!document.querySelector(".harness-update-dialog [role=alert]").textContent'))
        self.assertIn('配置异常', self._api_sidebar())
        self.resize_window(860, 720)
        self._assert_sidebar_layout()
        self.screenshot('partial-failure')
        pi.write_text(original)
        self.click('重试失败项')
        self._wait('仅重试失败项', lambda: self._js('return window.harnessCalls.length') == 3)
        self.assertEqual(self._js('return window.harnessCalls[2]'), ['sync_harness', {'harness': 'pi'}])
        self._release_sync()
        self.wait_text('已更新 2 个代理配置')
        self.assertIn('运行中', self._api_sidebar())
        self.click('知道了')

    def test_harness_settings(self):
        for client in ['.codex', '.pi/agent', '.gemini', '.config/opencode', '.claude']:
            (self.home / client).mkdir(parents=True, exist_ok=True)
        pi = self.home / '.pi/agent/mcp.json'
        original = {'mcpServers': {'other': {'command': 'unrelated'}}}
        pi.write_text(json.dumps(original))
        self.click_prefix('接口服务')
        self.wait_text('代理接入', 'MCP: social-workspace', 'Skill: social-library',
                       'Codex', 'Pi', 'OpenCode', 'Antigravity', 'Claude Code', '请先在上方填写')
        self.assertFalse(self._find('一键同步全部', 'button', True))
        self.click('随机生成')
        self.wait_text('上方配置有未保存修改')
        self.assertFalse(self._find('同步 Pi', 'button', True))
        self.click('保存配置')
        self.wait_text('接口服务尚未开启')
        with self.observe('sync_all_harnesses') as batch:
            self.click('一键同步全部')
        self.assertTrue(batch.ok, batch.error)
        self.assertEqual(batch.data['updated'], 5)
        self.wait_text('已同步 5 个客户端', 'MCP ✓ · Skill ✓')
        self.assertEqual(json.loads(pi.read_text())['mcpServers']['social-workspace']['url'],
                         'http://127.0.0.1:18321/mcp')
        skill = self.home / '.pi/agent/skills/social-library/SKILL.md'
        self.assertTrue(skill.is_file())
        self.fill('监听端口', '18322')
        self.wait_text('上方配置有未保存修改')
        self.assertFalse(self._find('同步 Pi', 'button', True))
        self.click('保存配置')
        self.wait_text('需更新', '端口或 IP 已变更')
        self.assertIn('需更新', self._api_sidebar())
        self.assertFalse(self._js('return !!document.querySelector(".harness-update-dialog[open]")'))
        self._js('document.querySelector(".harness").scrollIntoView({block:"end"})')
        self.click('同步 Pi')
        self.wait_text('Pi 已同步')
        self.assertEqual(json.loads(pi.read_text())['mcpServers']['social-workspace']['url'],
                         'http://127.0.0.1:18322/mcp')
        self._js('document.querySelector("[data-harness=pi]").scrollIntoView({block:"center"})')
        self.screenshot('updated')
        self.click('移除 Pi')
        self.wait_text('Pi 已移除', '未配置')
        self.assertEqual(json.loads(pi.read_text()), original)
        self.assertFalse(skill.parent.exists())
        self.assertTrue((self.home / '.codex/skills/social-library/SKILL.md').is_file())
        self._js('document.querySelector(".harness").scrollIntoView({block:"end"})')
        self.screenshot('harnesses')

    def test_local_listener(self):
        self.click_prefix('接口服务')
        self.assertEqual(self.value('监听 IP'), '0.0.0.0')
        self.assertEqual(self.value('监听端口'), '18321')
        self.click('复制 MCP 配置')
        self._wait('缺少令牌提示', lambda: '请先填写访问 Token' in self.page_text())
        self.fill('访问 Token', 'short')
        self.click('复制 MCP 配置')
        self._wait('令牌过短提示', lambda: '复制 MCP 配置需要至少 16 位' in self.page_text())
        self.assertFalse(self._js('return !!document.querySelector("dialog[open]")'))
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0))
            port = sock.getsockname()[1]
        self.fill('监听 IP', '127.0.0.1')
        self.fill('监听端口', str(port))
        self.click('启用接口服务')
        self.click('随机生成')
        token = self.value('访问 Token')
        self.assertGreaterEqual(len(token), 16)
        with self.observe('save_api_service_settings') as saved:
            self.click('保存配置')
        self.assertTrue(saved.ok, saved.error)
        self.assertEqual(saved.data['status'], 'running')
        self.assertEqual(saved.data['listeningAddr'], f'127.0.0.1:{port}')
        self.screenshot('running')
        self.click('复制 MCP 配置')
        self._wait('复制 MCP 配置', lambda: 'MCP 配置（含 Token）已复制' in self.page_text())
        base = f'http://127.0.0.1:{port}'
        headers = {'Authorization': 'Bearer ' + token, 'Content-Type': 'application/json'}
        with LOCAL.open(Request(base + '/api/v1/authors', headers=headers), timeout=5) as r:
            self.assertEqual(json.load(r)['data'], [])
        rpc = json.dumps({'jsonrpc': '2.0', 'method': 'tools/list', 'id': 1}).encode()
        with LOCAL.open(Request(base + '/mcp', data=rpc, headers=headers), timeout=5) as r:
            names = [tool['name'] for tool in json.load(r)['result']['tools']]
            self.assertEqual(
                names,
                [
                    'list_short_posts',
                    'get_short_post',
                    'get_short_post_image',
                    'list_comments',
                    'list_authors',
                    'list_articles',
                    'get_article',
                    'get_articles_batch',
                    'get_article_metrics',
                    'get_article_image',
                    'get_article_video_info',
                    'get_article_video_frames',
                    'list_youtube_videos',
                    'get_youtube_video',
                    'list_bilibili_videos',
                    'get_bilibili_video',
                ],
            )
        self.click('随机生成')
        self.click('放弃修改')
        self.assertEqual(self.value('访问 Token'), token)
        self.click('启用接口服务')
        with self.observe('save_api_service_settings') as disabled:
            self.click('保存配置')
        self.assertEqual(disabled.data['status'], 'stopped')
