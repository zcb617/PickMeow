import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
from unittest.mock import patch

from app import AppTest, DESKTOP


class TestAbout(AppTest):
    def setUp(self):
        browser = Path(self.enterContext(tempfile.TemporaryDirectory(prefix='social-browser-'))) / 'browser'
        browser.write_text('#!/bin/sh\nprintf "%s\\n" "$1" > "$HOME/opened-url"\n')
        browser.chmod(0o700)
        with patch.dict(os.environ, BROWSER=str(browser)):
            super().setUp()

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
            self.click('系统设置')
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
        self._js('''
            window.e2eUpdate = { settings: {autoCheck:true,autoDownload:false}, phase:'available',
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
        self.assertEqual(checkboxes(), [checked, unchecked])
        self._js('window.e2eUpdate.settings = {autoCheck:false, autoDownload:true}')
        self._wait('两个复选框切换后沿用统一对勾', lambda: checkboxes() == [unchecked, checked])
        self._js('window.e2eUpdate.settings = {autoCheck:true, autoDownload:false}')
        self._wait('还原更新设置', lambda: checkboxes() == [checked, unchecked])
        self.screenshot('update-available')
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
        for phase in ['unchecked', 'checking', 'current', 'failed']:
            self._js('window.e2eUpdate.phase = arguments[0]', phase)
            self._wait('无更新徽标 ' + phase, lambda: sidebar_badge() == '')
            self.assertTrue(self._find('系统设置', 'button', True))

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
            self.click('系统设置')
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