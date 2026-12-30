import json
import socket
from urllib.request import Request

from app import AppTest, LOCAL


class TestApiService(AppTest):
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
                ],
            )
        self.click('随机生成')
        self.click('放弃修改')
        self.assertEqual(self.value('访问 Token'), token)
        self.click('启用接口服务')
        with self.observe('save_api_service_settings') as disabled:
            self.click('保存配置')
        self.assertEqual(disabled.data['status'], 'stopped')
