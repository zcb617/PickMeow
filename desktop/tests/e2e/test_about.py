from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import threading
from unittest.mock import patch

from app import AppTest, DESKTOP


# Only the external CLI is replaced: the page, generated IPC and Rust manager stay real.
# The shared fixture installs this before startup probing, inside this case's HOME.
YTD_CLI = r'''#!/usr/bin/python3
import json
from pathlib import Path
import sys

home = Path(__file__).resolve().parent
args = sys.argv[1:]
with (home / 'ytd-calls.jsonl').open('a') as calls:
    calls.write(json.dumps(args) + '\n')
assert args in (["version", "--json"], ["update", "--check", "--json"],
                ["update", "--yes", "--json"]), args
state = home / 'ytd-version'
if not state.exists():
    state.write_text('0.3.4')
current = state.read_text()
latest = '0.3.6'
revision = 2 if current == latest else 1
if args[0] == 'version':
    data = {'version': current, 'revision': revision, 'api_version': 1, 'distribution': 'deb'}
else:
    checking = '--check' in args
    marker = home / ('ytd-fail-check' if checking else 'ytd-fail-update')
    if marker.exists():
        message = '隔离 ytd 检查失败' if checking else '隔离 ytd 更新失败'
        print(json.dumps({'ok': False, 'data': None,
                          'error': {'code': 'EXECUTION_FAILED', 'message': message}}))
        sys.exit(1)
    data = {'distribution': 'deb', 'current': current, 'current_revision': revision,
            'latest': latest, 'latest_revision': 2, 'available': current != latest}
    if not checking:
        state.write_text(latest)
        data.update(updated=True, available=False, message='ytd 更新完成')
print(json.dumps({'ok': True, 'data': data, 'error': None}))
'''


class TestAbout(AppTest):
    ytd_fixture = YTD_CLI

    def setUp(self):
        browser = Path(self.enterContext(tempfile.TemporaryDirectory(prefix='social-browser-'))) / 'browser'
        browser.write_text('#!/bin/sh\nprintf "%s\\n" "$1" > "$HOME/opened-url"\n')
        browser.chmod(0o700)
        # Reject client HTTPS CONNECT locally; real IPC must never reach GitHub.
        self.update_requests = []
        requests = self.update_requests

        class UpdateProxy(BaseHTTPRequestHandler):
            def do_CONNECT(self):
                requests.append(self.path)
                self.send_error(503, 'Offline E2E update check')

            def log_message(self, *_args):
                pass

        proxy = self.enterContext(ThreadingHTTPServer(('127.0.0.1', 0), UpdateProxy))
        threading.Thread(target=proxy.serve_forever, daemon=True).start()
        self.addCleanup(proxy.shutdown)
        address = f'http://127.0.0.1:{proxy.server_port}'
        env = {key: address for key in ('HTTP_PROXY', 'HTTPS_PROXY', 'ALL_PROXY',
                                        'http_proxy', 'https_proxy', 'all_proxy')}
        env.update(BROWSER=str(browser), NO_PROXY='localhost,127.0.0.1,::1',
                   no_proxy='localhost,127.0.0.1,::1')
        with patch.dict(os.environ, env):
            super().setUp()

    def sidebar_notice(self):
        return self._js('''
            const button = [...document.querySelectorAll('aside .side button')]
                .find(button => button.textContent.trim().startsWith('系统设置'));
            const badge = button?.querySelector('.badge');
            return {label: badge?.textContent.trim() || '', title: button?.title || '',
                    kind: badge?.classList.contains('warn') ? 'warn' : badge ? 'info' : ''};
        ''')

    def set_client_status(self, phase='current'):
        self._js('''
            window.e2eUpdate = {settings: {autoCheck:true, autoDownload:false,checkIntervalHours:6,
                  ytdAutoCheck:true,ytdAutoDownload:false,ytdCheckIntervalHours:6}, phase:arguments[0],
                latest:'10.20.30', percent:45, error:null, releases:[]};
        ''', phase)

    def set_ytd_status(self, **changes):
        status = {
            'requiredApiVersion': 1, 'minVersion': '0.3.4', 'recommendedVersion': '0.3.6',
            'installedVersion': '0.3.6', 'installedRevision': 2, 'installedApiVersion': 1,
            'distribution': 'deb', 'compatibility': 'compatible', 'phase': 'current',
            'latestVersion': '0.3.6', 'latestRevision': 2, 'updateAvailable': False,
            'canSelfUpdate': False, 'message': None, 'error': None,
        }
        status.update(changes)
        self._js('window.e2eYtd = arguments[0]', status)

    def ytd_row(self):
        return self._js('''
            const row = document.querySelector('.ytd-row');
            if (!row) return null;
            return {tags: [...row.querySelectorAll('h3 em')].map(el => el.textContent.trim()),
                meta: row.querySelector('.update-meta')?.textContent.trim() || '',
                buttons: [...row.querySelectorAll('button')].map(button =>
                    [button.textContent.trim(), button.disabled, button.classList.contains('primary')])};
        ''')

    def recommended_ytd(self):
        return self._js('''
            return [...document.querySelectorAll('.about-info .row')]
                .find(row => row.querySelector('dt').textContent.trim() === 'ytd 推荐版本')
                ?.querySelector('dd').textContent.trim() || '';
        ''')

    def click_ytd_button(self, name):
        button = self._wait('ytd 按钮 ' + name, lambda: self._js('''
            return [...document.querySelectorAll('.ytd-row button')].find(button =>
                button.textContent.trim() === arguments[0] && !button.disabled &&
                button.getClientRects().length) || null;
        ''', name))
        self._call(f'/element/{button["element-6066-11e4-a52e-4f735466cecf"]}/click', {})

    def ytd_calls(self):
        return [json.loads(line) for line in (self.home / 'ytd-calls.jsonl').read_text().splitlines()]

    def test_about_info_local_changelog_and_github(self):
        root = DESKTOP.parent
        version = json.loads((DESKTOP / 'package.json').read_text())['version']
        revision = None
        if (root / '.git').exists():
            env = {key: value for key, value in os.environ.items() if not key.upper().startswith('GIT_')}
            revision = subprocess.check_output(
                ['git', '--git-dir=.git', 'rev-parse', '--short=7', 'HEAD'], cwd=root, env=env, text=True,
            ).strip()
        with self.observe('about_info') as metadata:
            self.click_prefix('系统设置')
        self.assertTrue(metadata.ok, metadata.error)
        self.assertEqual(metadata.args, {})
        self.assertEqual(metadata.data, {
            'version': version, 'revision': revision, 'os': 'linux',
            'arch': metadata.data['arch'], 'development': True,
        })
        self.assertTrue(metadata.data['arch'])
        display_version = f'{version}-dev' + (f'.{revision}' if revision else '')
        self.wait_text('关于拾喵', display_version, revision or '未记录', f'Linux ({metadata.data["arch"]})')
        changelog = root / 'CHANGELOG.md'
        source = changelog.read_text() if changelog.exists() else ''
        entries = re.split(r'^##[ \t]+([^\n]+)\n', source, flags=re.MULTILINE)
        if len(entries) > 1:
            expected = [[v.strip(), notes.strip()] for v, notes in zip(entries[1::2], entries[2::2])]
            visible = self._js('''
                return [...document.querySelectorAll('.changelog .release')]
                    .filter(row => row.getClientRects().length)
                    .map(row => [row.querySelector('strong').innerText, row.querySelector('p').innerText])
            ''')
            self.assertEqual(visible, expected)
        else:
            self.wait_text('此构建未附带更新日志。')
        self.screenshot('about')
        with self.observe('open_project_home') as opened:
            self.click('GitHub 项目')
        self.assertTrue(opened.ok, opened.error)
        self.assertEqual(opened.args, {})
        self.assertIsNone(opened.data)
        destination = self.home / 'opened-url'
        self._wait('系统浏览器收到链接', lambda: destination.is_file() and destination.stat().st_size)
        self.assertEqual(destination.read_text().strip(), 'https://github.com/zcb617/PickMeow')

    def test_updates_layout_and_labels(self):
        self.set_ytd_status()
        self._js('''
            window.e2eUpdate = { settings: {autoCheck:true,autoDownload:false,checkIntervalHours:6,
                  ytdAutoCheck:true,ytdAutoDownload:false,ytdCheckIntervalHours:6}, phase:'available',
              latest:'10.20.30', percent:0, error:null, releases:[{version:'10.20.30',notes:'新版说明'}] }
        ''')
        def sidebar_badge():
            return self._js('''return [...document.querySelectorAll('aside .side button')]
                .find(button => button.textContent.trim().startsWith('系统设置'))
                .querySelector('.badge')?.textContent.trim() || '' ''')

        self._wait('未进入设置即显示可更新', lambda: sidebar_badge() == '可更新')
        self.click_prefix('系统设置')
        self.wait_text('当前版本', '最新版本', '新版说明', '下载更新', '可更新')
        self.assertEqual(self._js('''return Array.from(document.querySelectorAll('section h2'),
            h => h.textContent).slice(-3)'''), ['同步参数', '更新设置', '关于拾喵'])
        self.assertEqual(self._js('''return Array.from(document.querySelectorAll('.version-label em'),
            e => [e.textContent, getComputedStyle(e).textAlign,
              e.offsetWidth === e.previousElementSibling.offsetWidth])'''),
            [['最新', 'center', True], ['当前', 'center', True]])
        def checkboxes():
            return self._js('''
                return [...document.querySelectorAll('.updates input[type=checkbox]')].map(box => {
                    const style = getComputedStyle(box);
                    return [box.checked, style.width, style.height,
                            style.backgroundImage.includes('data:image/svg+xml')];
                })
            ''')

        checked = [True, '14px', '14px', True]
        unchecked = [False, '14px', '14px', False]
        self.assertEqual(checkboxes(), [checked, unchecked, checked, unchecked])
        self._js('Object.assign(window.e2eUpdate.settings, {autoCheck:false, autoDownload:true})')
        self._wait('两个复选框切换后沿用统一对勾', lambda: checkboxes() == [unchecked, checked, checked, unchecked])
        self._js('Object.assign(window.e2eUpdate.settings, {autoCheck:true, autoDownload:false})')
        self._wait('还原更新设置', lambda: checkboxes() == [checked, unchecked, checked, unchecked])
        self.set_ytd_status(updateAvailable=True, canSelfUpdate=True, phase='available',
                            installedVersion='0.3.6', latestVersion='0.3.7')
        self._wait('两边有新版时操作并列', lambda: self.ytd_row()['buttons'] == [
            ['重新检查', False, False], ['更新 ytd', False, True],
        ])
        self.assertEqual(self._js('''return [...document.querySelectorAll('.updates:not(.ytd-row) button')]
            .map(button => button.textContent.trim())'''), ['检查更新', '下载更新'])
        print('设计对照窗口：', self._js('return {width:innerWidth,height:innerHeight,scale:devicePixelRatio}'))
        self.screenshot('update-available')
        self._js('document.querySelector("#updates-heading").scrollIntoView({block:"start"})')
        self.screenshot('update-design-comparison')
        self._js("window.e2eUpdate.phase='downloading';window.e2eUpdate.percent=45")
        self.wait_text('取消下载', '45%')
        self._wait('侧边栏同步下载中', lambda: sidebar_badge() == '下载中')
        self.assertIn('45%', self._js('''return [...document.querySelectorAll('aside .side button')]
            .find(button => button.textContent.trim().startsWith('系统设置')).title'''))
        self.screenshot('update-downloading')
        self._js("window.e2eUpdate.phase='ready'")
        self.wait_text('待安装', '重启并安装')
        self._wait('侧边栏同步待安装', lambda: sidebar_badge() == '待安装')
        self.screenshot('update-ready')
        self._js("window.e2eUpdate.phase='installing'")
        self._wait('侧边栏同步安装中', lambda: sidebar_badge() == '安装中')
        self.set_ytd_status()
        for phase in ['unchecked', 'checking', 'current', 'failed']:
            self._js('window.e2eUpdate.phase = arguments[0]', phase)
            self._wait('无更新徽标 ' + phase, lambda: sidebar_badge() == '')
            self.assertTrue(self._find('系统设置', 'button', True))
            self.assertEqual(self._js('''return document.querySelectorAll('.updates:not(.ytd-row) button').length'''), 1)

    def test_github_retry_clears_only_the_github_error(self):
        self._js('''
            window.e2eAboutErrors = {
                about_info: '版本测试失败',
                open_project_home: '项目打开测试失败',
            }
        ''')

        def alerts():
            return self._js('''
                return [...document.querySelectorAll('section[aria-labelledby="about-heading"] [role="alert"]')]
                    .map(alert => alert.textContent)
            ''')

        version_error = '无法读取版本信息：版本测试失败'
        with self.observe('about_info') as metadata:
            self.click_prefix('系统设置')
        self.assertFalse(metadata.ok)
        self._wait('显示版本读取错误', lambda: alerts() == [version_error])

        with self.observe('open_project_home') as failed:
            self.click('GitHub 项目')
        self.assertFalse(failed.ok)
        self._wait('同时显示版本和项目打开错误', lambda: alerts() == [version_error, '项目打开测试失败'])

        with self.observe('open_project_home') as retry:
            self.click('GitHub 项目')
        self.assertTrue(retry.ok, retry.error)
        self._wait('重试成功后仅保留版本读取错误', lambda: alerts() == [version_error])

    def test_ytd_sidebar_notices_and_client_update_priority(self):
        self.set_client_status()
        missing = {'compatibility': 'missing', 'phase': 'idle', 'installedVersion': None,
                   'installedRevision': None, 'installedApiVersion': None, 'distribution': None,
                   'latestVersion': None, 'latestRevision': None}
        cases = [
            ('missing', missing, '需处理', 'warn', '未检测到视频采集引擎 ytd'),
            ('incompatible', {'compatibility': 'incompatible', 'installedVersion': '0.3.3'},
             '需处理', 'warn', 'ytd 0.3.3 与拾喵不兼容，请升级至 0.3.6+'),
            ('recommended', {'compatibility': 'updateRecommended', 'installedVersion': '0.3.4',
                             'latestVersion': None},
             '可更新', 'info', 'ytd 0.3.4 建议升级至 0.3.6，点击前往更新'),
            ('available', {'updateAvailable': True, 'phase': 'available', 'latestVersion': '0.3.7'},
             '可更新', 'info', 'ytd 0.3.6 建议升级至 0.3.7，点击前往更新'),
            ('updating', {'phase': 'updating', 'updateAvailable': True, 'latestVersion': '0.3.7'},
             '更新中', 'info', '正在更新视频采集引擎 ytd'),
            ('compatible', {}, '', '', ''),
        ]
        for name, status, label, kind, title in cases:
            with self.subTest(state=name):
                self.set_ytd_status(**status)
                expected = {'label': label, 'kind': kind, 'title': title}
                self._wait('ytd 侧边栏状态 ' + name, lambda: self.sidebar_notice() == expected)

        self.set_ytd_status(**missing)
        self._wait('客户端无更新时显示 ytd 提醒', lambda: self.sidebar_notice()['label'] == '需处理')
        for phase, label, title in [
            ('available', '可更新', '发现新版本 10.20.30，点击前往更新'),
            ('downloading', '下载中', '正在下载新版本 10.20.30（45%）'),
            ('ready', '待安装', '新版本 10.20.30 已下载，点击前往重启安装'),
            ('installing', '安装中', '正在安装新版本 10.20.30'),
        ]:
            with self.subTest(client=phase):
                self.set_client_status(phase)
                expected = {'label': label, 'kind': 'warn' if phase == 'ready' else 'info',
                            'title': title + ' · 未检测到视频采集引擎 ytd'}
                self._wait('拾喵更新角标优先 ' + phase, lambda: self.sidebar_notice() == expected)
        self.set_client_status()
        self._wait('客户端提醒消失后恢复 ytd 提醒', lambda: self.sidebar_notice() == {
            'label': '需处理', 'kind': 'warn', 'title': '未检测到视频采集引擎 ytd',
        })

    def test_ytd_settings_status_labels_and_controls(self):
        self.set_client_status()
        self.set_ytd_status()
        self.click_prefix('系统设置')
        self.wait_text('视频采集引擎（ytd）', '自动检查更新', '自动下载新版本')
        check = [['检查更新', False, False]]
        cases = [
            ('missing', {'compatibility': 'missing', 'phase': 'idle', 'installedVersion': None,
                         'installedRevision': None, 'installedApiVersion': None, 'distribution': None,
                         'latestVersion': None, 'latestRevision': None},
             ['未安装'], [['重新检测', False, False]], '未检测到本地 ytd'),
            ('source', {'distribution': 'source', 'phase': 'idle'},
             ['源码版', '版本兼容'], check, '当前版本 0.3.6'),
            ('incompatible', {'compatibility': 'incompatible', 'installedVersion': '0.3.3'},
             ['版本不兼容'], check, '当前版本 0.3.3'),
            ('recommended', {'compatibility': 'updateRecommended', 'installedVersion': '0.3.4',
                             'latestVersion': None},
             ['建议升级'], check, '当前版本 0.3.4'),
            ('available', {'updateAvailable': True, 'canSelfUpdate': True, 'phase': 'available',
                           'distribution': 'tarGz', 'latestVersion': '0.3.7'},
             ['可更新至 0.3.7'], [['重新检查', False, False], ['更新 ytd', False, True]],
             '最新版本 0.3.7'),
            ('updating', {'phase': 'updating', 'updateAvailable': True, 'latestVersion': '0.3.7'},
             ['正在更新…'], [['重新检查', True, False], ['正在更新…', True, True]], '当前版本 0.3.6'),
            ('checking', {'phase': 'checking'},
             ['检查中…'], [['正在检查…', True, False]], '当前版本 0.3.6'),
            ('failed', {'phase': 'failed', 'compatibility': 'unknown'},
             ['检查失败'], check, '当前版本 0.3.6'),
            ('unknown', {'phase': 'idle', 'compatibility': 'unknown'},
             ['无法识别版本'], check, '当前版本 0.3.6'),
            ('compatible', {'phase': 'idle'}, ['版本兼容'], check, '当前版本 0.3.6'),
            ('current', {}, ['已是最新'], check, '当前版本 0.3.6'),
        ]
        for name, status, tags, buttons, text in cases:
            with self.subTest(state=name):
                self.set_ytd_status(**status)

                def settled():
                    row = self.ytd_row()
                    return row and row['tags'] == tags and row['buttons'] == buttons and text in row['meta']

                self._wait('ytd 设置行 ' + name, settled)
                self.assertIn('推荐 0.3.6+', self.ytd_row()['meta'])
                self._wait('关于拾喵显示推荐版本', lambda: self.recommended_ytd() == '0.3.6+')
                if name == 'missing':
                    with self.observe('check_ytd_update') as redetected:
                        self.click_ytd_button('重新检测')
                    self.assertTrue(redetected.ok, redetected.error)
                    self.assertEqual(redetected.args, {})
                    self.assertEqual(redetected.data['compatibility'], 'missing')
                    self.assertFalse(redetected.data['canSelfUpdate'])

    def test_ytd_settings_errors_and_messages(self):
        self.set_client_status()
        self.set_ytd_status(error='ytd 状态错误', message='错误存在时不应显示此消息')
        self.click_prefix('系统设置')

        def notices():
            return self._js('''
                const section = document.querySelector('section[aria-labelledby="updates-heading"]');
                return {alerts: [...section.querySelectorAll('[role="alert"]')].map(el => el.textContent),
                    messages: [...section.querySelectorAll('.update-message')].map(el => el.textContent)};
            ''')

        self._wait('ytd 错误优先于消息', lambda: notices() == {'alerts': ['ytd 状态错误'], 'messages': []})
        self.assertEqual(self.alert(), 'ytd 状态错误')
        self.set_ytd_status(message='源码版请在 ytd 仓库目录执行 git pull 更新')
        self._wait('ytd 消息独立展示', lambda: notices() == {
            'alerts': [], 'messages': ['源码版请在 ytd 仓库目录执行 git pull 更新'],
        })
        self.set_ytd_status()
        self._wait('恢复后清除 ytd 消息', lambda: notices() == {'alerts': [], 'messages': []})

    def test_ytd_real_backend_check_update_and_client_check(self):
        self.assertFalse(self._js('return !!window.e2eYtd || !!window.e2eUpdate'))
        self._wait('启动时真实后端已探测隔离 ytd', lambda: (self.home / 'ytd-version').exists())
        self._wait('启动时显示旧版 ytd 提醒', lambda: self.sidebar_notice()['label'] == '可更新')
        self.assertEqual(self.ytd_calls(), [['version', '--json']])
        self.click_prefix('系统设置')
        self.wait_text('视频采集引擎（ytd）')
        self._wait('启动探测结果显示在设置页', lambda: self.ytd_row()['tags'] == ['建议升级'])
        self.assertIn('当前版本 0.3.4', self.ytd_row()['meta'])
        self.assertIn('推荐 0.3.6+', self.ytd_row()['meta'])
        self._wait('真实后端推荐版本', lambda: self.recommended_ytd() == '0.3.6+')
        self.assertEqual(self.ytd_row()['buttons'], [['检查更新', False, False]])

        with self.observe('check_ytd_update') as checked:
            self.click_ytd_button('检查更新')
        self.assertTrue(checked.ok, checked.error)
        self.assertEqual(checked.args, {})
        self.assertEqual((checked.data['installedVersion'], checked.data['latestVersion'],
                          checked.data['compatibility'], checked.data['phase']),
                         ('0.3.4', '0.3.6', 'updateRecommended', 'available'))
        self.assertTrue(checked.data['updateAvailable'])
        self.assertTrue(checked.data['canSelfUpdate'])
        self._wait('真实检查后提供更新按钮', lambda: self.ytd_row()['buttons'] == [
            ['重新检查', False, False], ['更新 ytd', False, True],
        ])
        self.assertIn('最新版本 0.3.6', self.ytd_row()['meta'])
        self.assertEqual(self.ytd_calls(), [
            ['version', '--json'], ['version', '--json'], ['update', '--check', '--json'],
        ])

        with self.observe('check_ytd_update') as rechecked:
            self.click_ytd_button('重新检查')
        self.assertTrue(rechecked.ok, rechecked.error)
        self.assertTrue(rechecked.data['canSelfUpdate'])
        self._wait('重新检查已结束', lambda: self.ytd_row()['buttons'] == [
            ['重新检查', False, False], ['更新 ytd', False, True],
        ])

        # The client check is independent of the YTD check and reaches only the local proxy.
        before = self.ytd_calls()
        with self.observe('run_update') as client:
            self.click('检查更新')
        self.assertTrue(client.ok, client.error)
        self.assertEqual(client.args, {'action': 'check'})
        self.assertEqual(self.ytd_calls(), before)
        self.assertEqual(self.update_requests, ['github.com:443'])
        self.wait_text('检查更新失败，请稍后重试')
        self._wait('拾喵检查后仍可更新 ytd', lambda: self.ytd_row()['buttons'] == [
            ['重新检查', False, False], ['更新 ytd', False, True],
        ])

        with self.observe('update_ytd') as updated:
            self.click_ytd_button('更新 ytd')
        self.assertTrue(updated.ok, updated.error)
        self.assertEqual(updated.args, {})
        self.assertEqual((updated.data['installedVersion'], updated.data['installedRevision'],
                          updated.data['compatibility'], updated.data['phase']),
                         ('0.3.6', 2, 'compatible', 'current'))
        self.assertFalse(updated.data['updateAvailable'])
        self.assertFalse(updated.data['canSelfUpdate'])
        self.assertEqual((self.home / 'ytd-version').read_text(), '0.3.6')
        self._wait('更新完成后不再显示更新按钮', lambda: self.ytd_row()['tags'] == ['已是最新']
                   and self.ytd_row()['buttons'] == [['检查更新', False, False]])
        self.assertIn('当前版本 0.3.6', self.ytd_row()['meta'])
        self.wait_text('ytd 更新完成')
        self._wait('真实更新完成后侧边栏清空', lambda: self.sidebar_notice() == {
            'label': '', 'kind': '', 'title': '',
        })
        self.assertEqual(self.ytd_calls(), [
            ['version', '--json'], ['version', '--json'], ['update', '--check', '--json'],
            ['version', '--json'], ['update', '--check', '--json'],
            ['update', '--yes', '--json'], ['version', '--json'],
        ])
        self.assertFalse(self._js('return !!window.e2eYtd || !!window.e2eUpdate'))

    def test_ytd_real_backend_failures_preserve_version_and_retry(self):
        self.assertFalse(self._js('return !!window.e2eYtd || !!window.e2eUpdate'))
        self._wait('旧版 ytd 已启动探测', lambda: self.sidebar_notice()['label'] == '可更新')
        self.click_prefix('系统设置')
        check_failure = self.home / 'ytd-fail-check'
        check_failure.touch()
        with self.observe('check_ytd_update') as failed_check:
            self.click_ytd_button('检查更新')
        # check_ytd_update returns a successful envelope with a failed phase and actionable error.
        self.assertTrue(failed_check.ok, failed_check.error)
        self.assertEqual(failed_check.data['phase'], 'failed')
        self.assertEqual(failed_check.data['error'], '隔离 ytd 检查失败')
        self.assertEqual(self.alert(), '隔离 ytd 检查失败')
        self.assertEqual((self.home / 'ytd-version').read_text(), '0.3.4')
        self.assertFalse(failed_check.data['canSelfUpdate'])
        self.assertIsNone(self._find('更新 ytd', 'button'))

        check_failure.unlink()
        with self.observe('check_ytd_update') as retried:
            self.click_ytd_button('检查更新')
        self.assertTrue(retried.ok, retried.error)
        self.assertIsNone(retried.data['error'])
        self.assertTrue(retried.data['canSelfUpdate'])
        update_failure = self.home / 'ytd-fail-update'
        update_failure.touch()
        with self.observe('update_ytd') as failed_update:
            self.click_ytd_button('更新 ytd')
        self.assertFalse(failed_update.ok)
        self.assertEqual(failed_update.error, '隔离 ytd 更新失败')
        self.assertEqual(self.alert(), '隔离 ytd 更新失败')
        self.assertEqual((self.home / 'ytd-version').read_text(), '0.3.4')
        self._wait('更新失败保留重试按钮', lambda: self.ytd_row()['buttons'] == [
            ['重新检查', False, False], ['更新 ytd', False, True],
        ])

        update_failure.unlink()
        with self.observe('update_ytd') as retried_update:
            self.click_ytd_button('更新 ytd')
        self.assertTrue(retried_update.ok, retried_update.error)
        self.assertEqual(retried_update.data['installedVersion'], '0.3.6')
        self.assertIsNone(retried_update.data['error'])
        self._wait('重试成功后清除错误', lambda: not self._js('''
            return document.querySelector('section[aria-labelledby="updates-heading"] [role="alert"]');
        '''))
        self._wait('重试成功后清除角标', lambda: not self.sidebar_notice()['label'])
        self.assertEqual(self.ytd_calls().count(['update', '--check', '--json']), 2)
        self.assertEqual(self.ytd_calls().count(['update', '--yes', '--json']), 2)
        self.assertEqual(self.update_requests, [])

    def update_option(self, name):
        box = self._wait(name, lambda: self._find(name, 'input[type=checkbox]', True))
        self._call(f'/element/{box["element-6066-11e4-a52e-4f735466cecf"]}/click', {})

    def update_settings(self):
        paths = list(self.home.rglob('updates.json'))
        self.assertEqual(len(paths), 1, paths)
        return json.loads(paths[0].read_text())

    def test_update_preferences_save_independently_and_keep_disabled_values(self):
        self.click_prefix('系统设置')
        expected = dict(autoCheck=True, autoDownload=False, checkIntervalHours=6,
                        ytdAutoCheck=True, ytdAutoDownload=False, ytdCheckIntervalHours=6)
        for name, key, value in [
            ('拾喵检查间隔（小时）', 'checkIntervalHours', 1),
            ('YTD检查间隔（小时）', 'ytdCheckIntervalHours', 12),
        ]:
            with self.observe('configure_updates') as saved:
                self.fill(name, str(value))
            expected[key] = value
            self.assertTrue(saved.ok, saved.error)
            self.assertEqual(saved.args, {'request': expected})
            self.assertEqual(self.update_settings(), expected)
        for name, key in [('YTD自动下载新版本', 'ytdAutoDownload'),
                          ('YTD自动检查更新', 'ytdAutoCheck')]:
            with self.observe('configure_updates') as saved:
                self.update_option(name)
            expected[key] = not expected[key]
            self.assertTrue(saved.ok, saved.error)
            self.assertEqual(saved.args['request'], expected)
            self.assertEqual(self.update_settings(), expected)
        self._wait('关闭后保留值并禁用附属控件', lambda: self._js('''
            const download = document.querySelector('[aria-label="YTD自动下载新版本"]');
            const interval = document.querySelector('[aria-label="YTD检查间隔（小时）"]');
            return download.disabled && download.checked && interval.disabled && interval.value === '12';
        '''))
        # Auto-check off does not disable manual checking; saved auto-download still applies.
        with self.observe('check_ytd_update') as checked:
            self.click_ytd_button('检查更新')
        self.assertTrue(checked.ok, checked.error)
        self.assertEqual(checked.data['phase'], 'current')
        self.assertEqual((self.home / 'ytd-version').read_text(), '0.3.6')
        self.assertEqual(self.ytd_calls().count(['update', '--yes', '--json']), 1)
        self.assertEqual(self.update_requests, [])
        with self.observe('configure_updates') as saved:
            self.update_option('YTD自动检查更新')
        expected['ytdAutoCheck'] = True
        self.assertTrue(saved.ok, saved.error)
        self.assertEqual(self.update_settings(), expected)
        self.click_prefix('关注管理')
        self.click_prefix('系统设置')
        self.assertEqual(self.value('拾喵检查间隔（小时）'), '1')
        self.assertEqual(self.value('YTD检查间隔（小时）'), '12')
        self.assertEqual(self.update_requests, [])
        self.screenshot('independent-preferences')

    def test_update_interval_validation_and_save_failure_restore_backend_value(self):
        self.click_prefix('系统设置')
        for label in ['拾喵检查间隔（小时）', 'YTD检查间隔（小时）']:
            original = {str(path): path.read_bytes() for path in self.home.rglob('updates.json')}
            for invalid in ['', '0', '-1', '1.5', '4294967296']:
                self.fill(label, invalid)
                self.assertEqual(self.alert(), '请输入大于 0 的整数小时。')
                self.assertEqual({str(path): path.read_bytes() for path in self.home.rglob('updates.json')}, original)
            with self.observe('configure_updates') as valid:
                self.fill(label, '6')
            self.assertTrue(valid.ok, valid.error)
            self._wait('有效输入清除错误', lambda: not self._js('''
                return document.querySelector('.field-error');
            '''))
        before = self.update_settings()
        self._js("window.e2eAboutErrors = {configure_updates:'隔离配置保存失败'}")
        with self.observe('configure_updates') as failed:
            self.fill('拾喵检查间隔（小时）', '2', expected_value='6')
        self.assertFalse(failed.ok)
        self.assertEqual(self.alert(), '隔离配置保存失败')
        self._wait('保存失败回显后端原值', lambda: self.value('拾喵检查间隔（小时）') == '6')
        self.assertEqual(self.update_settings(), before)
        self._js("window.e2eAboutErrors = {configure_updates:'隔离开关保存失败'}")
        with self.observe('configure_updates') as failed:
            self.update_option('拾喵自动检查更新')
        self.assertFalse(failed.ok)
        self._wait('开关保存失败恢复原值', lambda: self._js('''
            return document.querySelector('[aria-label="拾喵自动检查更新"]').checked;
        '''))
        self.assertEqual(self.update_settings(), before)
        self.screenshot('save-failure')

    def test_ytd_enabling_auto_download_uses_existing_update_and_preserves_error(self):
        self.click_prefix('系统设置')
        with self.observe('check_ytd_update') as checked:
            self.click_ytd_button('检查更新')
        self.assertTrue(checked.ok, checked.error)
        self.assertEqual(checked.data['phase'], 'available')
        self.assertEqual(self.ytd_calls().count(['update', '--yes', '--json']), 0)
        marker = self.home / 'ytd-fail-update'
        marker.touch()
        with self.observe('configure_updates') as failed:
            self.update_option('YTD自动下载新版本')
        self.assertFalse(failed.ok)
        self.assertEqual(failed.error, '隔离 ytd 更新失败')
        self.assertEqual(self.alert(), '隔离 ytd 更新失败')
        self.assertTrue(self.update_settings()['ytdAutoDownload'])
        self.assertEqual((self.home / 'ytd-version').read_text(), '0.3.4')
        marker.unlink()
        with self.observe('check_ytd_update') as retry:
            self.click_ytd_button('重新检查')
        self.assertTrue(retry.ok, retry.error)
        self.assertEqual(retry.data['phase'], 'current')
        self.assertEqual((self.home / 'ytd-version').read_text(), '0.3.6')
        self.assertEqual(self.ytd_calls().count(['update', '--yes', '--json']), 2)
        self.assertEqual(self.update_requests, [])
