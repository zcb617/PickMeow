"""xvfb-run -a python3 -B tests/e2e/deb_smoke.py /path/to/package.deb"""
import os
from pathlib import Path
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import unittest
from urllib.parse import urlsplit

from app import AppTest


class InstalledWindow(AppTest):
    runtime = 'release'

    def test_release_about_matches_package_version(self):
        self.click_prefix('系统设置')
        self.wait_text('关于拾喵', '运行平台', '视频采集引擎（ytd）', 'ytd 推荐版本')

        def detected_fields():
            values = self._js('''
                return Object.fromEntries([...document.querySelectorAll('.about-info .row')]
                    .map(row => [row.querySelector('dt').textContent.trim(), row.querySelector('dd').textContent.trim()]))
            ''')
            return values if re.fullmatch(r'\d+\.\d+\.\d+\+', values.get('ytd 推荐版本', '')) else None

        fields = self._wait('ytd 推荐版本已显示', detected_fields)
        self.assertRegex(fields['ytd 推荐版本'], r'^\d+\.\d+\.\d+\+$')
        self.assertEqual(fields['当前版本'], os.environ['E2E_PACKAGE_VERSION'])
        self.assertRegex(fields['构建编号'], r'^(?:[0-9a-f]{7,64}|未记录)$')
        self.assertRegex(fields['运行平台'], r'^Linux \([^)]+\)$')

    def test_release_window(self):
        origin = urlsplit(self._js('return location.href'))
        self.assertEqual((origin.scheme, origin.hostname), ('http', '127.0.0.1'))
        self.assertTrue(origin.port)
        self._js('''
            window.__TAURI_INTERNALS__.invoke('list_follows').then(
              result => window.followResult = result,
              error => window.followResult = { error: String(error) })
        ''')
        result = self._wait('关注管理', lambda: self._js('return window.followResult || null'))
        self.assertEqual(result['code'], 200)
        self.assertEqual(result['data'], [])
        self.assertTrue((self.home / 'data/local.socialworkspace.desktop/library.sqlite').is_file())
        self.doCleanups()

        def released():
            with socket.socket() as probe:
                return probe.connect_ex(('127.0.0.1', origin.port)) != 0

        self._wait('退出后释放界面端口', released)


class InstalledTestMode(AppTest):
    def test_same_binary_uses_temporary_database(self):
        self.assertEqual(self._js('return location.search'), '?runtime=test')
        self.assertFalse((self.home / 'data/local.socialworkspace.desktop/library.sqlite').exists())
        self.assertEqual(len(list(self.home.rglob('library.sqlite'))), 1)


if __name__ == '__main__':
    package, = sys.argv[1:]
    version = subprocess.check_output(['dpkg-deb', '-f', package, 'Version'], text=True).strip()
    if not Path(package).name.startswith(f'social-desktop_{version}_'):
        sys.exit(f'DEB 文件名中的版本与包版本 {version} 不一致：{package}')
    os.environ['E2E_PACKAGE_VERSION'] = version
    with tempfile.TemporaryDirectory(prefix='social-deb-') as tmp:
        subprocess.run(['dpkg-deb', '-x', package, tmp], check=True)
        os.environ.pop('SOCIAL_DEV_URL', None)
        os.environ['E2E_BINARY'] = str(Path(tmp) / 'usr/bin/social-desktop')
        os.environ['E2E_DRIVER'] = shutil.which('WebKitWebDriver') or 'WebKitWebDriver'
        unittest.main(argv=[sys.argv[0]])
