"""Shared Linux Tauri test fixture. Business tests only import AppTest."""
import base64
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import tempfile
import threading
import time
from types import SimpleNamespace
import unittest
from urllib.error import HTTPError, URLError
from urllib.request import build_opener, ProxyHandler, Request

DESKTOP = Path(__file__).resolve().parents[2]
LOCAL = build_opener(ProxyHandler({}))


@contextmanager
def process(command, **kwargs):
    with subprocess.Popen(command, start_new_session=True, **kwargs) as child:
        try:
            yield child
        finally:
            # WebKitWebDriver may have launched the app before session creation failed.
            try:
                os.killpg(child.pid, signal.SIGTERM)
                child.wait(timeout=5)
            except ProcessLookupError:
                pass
            except subprocess.TimeoutExpired:
                os.killpg(child.pid, signal.SIGKILL)
                raise


class AppTest(unittest.TestCase):
    runtime = 'test'
    use_fxembed_fixture = False
    ytd_fixture = None

    def setUp(self):
        home = self.enterContext(tempfile.TemporaryDirectory(prefix="social-case-"))
        self.home = Path(home)
        env = dict(os.environ, HOME=home, TMPDIR=home, SOCIAL_E2E_HOME=home, XDG_DATA_HOME=home + '/data',
                   XDG_CONFIG_HOME=home + '/.config', XDG_CACHE_HOME=home + '/cache',
                   GDK_BACKEND='x11', LIBGL_ALWAYS_SOFTWARE='1', TAURI_WEBVIEW_AUTOMATION='true')
        # Keep harness configuration inside this case's HOME, not the invoking agent's directories.
        for name in ('CODEX_HOME', 'PI_CODING_AGENT_DIR'):
            env.pop(name, None)
        # Per-case command fixtures (e.g. ytd) precede installed tools only in the isolated app.
        env['PATH'] = home + os.pathsep + env['PATH']
        if self.ytd_fixture is not None:
            # Version probing starts before the first page mounts.
            cli = self.home / 'ytd'
            cli.write_text(self.ytd_fixture)
            cli.chmod(0o700)
        if self.use_fxembed_fixture:
            self.fxembed = {}
            responses = self.fxembed

            class Handler(BaseHTTPRequestHandler):
                def do_GET(self):
                    fixture = responses.get(self.path.split('?', 1)[0])
                    if fixture is None:
                        self.send_error(404)
                        return
                    body = json.dumps(fixture() if callable(fixture) else fixture).encode()
                    self.send_response(200)
                    self.send_header('Content-Type', 'application/json')
                    self.send_header('Content-Length', str(len(body)))
                    self.end_headers()
                    self.wfile.write(body)

                def log_message(self, *_args):
                    pass

            server = self.enterContext(ThreadingHTTPServer(('127.0.0.1', 0), Handler))
            threading.Thread(target=server.serve_forever, daemon=True).start()
            self.addCleanup(server.shutdown)
            env['SOCIAL_E2E_FXEMBED_PORT'] = str(server.server_port)
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0))
            port = sock.getsockname()[1]
        self.endpoint = f'http://127.0.0.1:{port}'
        driver = self.enterContext(process([env['E2E_DRIVER'], f'--port={port}'], env=env))

        def ready():
            if driver.poll() is not None:
                self.fail('WebKitWebDriver 启动失败')
            try:
                return self._call('/status')['ready']
            except URLError:
                return False

        self._wait('WebKitWebDriver', ready)
        options = {'webkitgtk:browserOptions': {
            'binary': env['E2E_BINARY'], 'args': [f'--runtime={self.runtime}']}}
        session = self._call('/session', {'capabilities': {'alwaysMatch': options}})
        self.endpoint += '/session/' + session['sessionId']
        self.addCleanup(self._call, '', method='DELETE')
        self._wait('应用挂载', lambda: self._js('return !!document.querySelector("#app[data-v-app]")'))

    def _call(self, path, data=None, method=None):
        body = None if data is None else json.dumps(data).encode()
        request = Request(self.endpoint + path, body, {'Content-Type': 'application/json'}, method=method)
        try:
            with LOCAL.open(request, timeout=25) as response:
                return json.load(response)['value']
        except HTTPError as error:
            raise AssertionError(f'WebDriver {path}: {error.read().decode()[:400]}') from error

    def _js(self, script, *args):
        return self._call('/execute/sync', {'script': script, 'args': args})

    def _wait(self, description, predicate, *, timeout=10):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            value = predicate()
            if value:
                return value
            time.sleep(0.05)
        self.fail(f'等待超时：{description}')

    def _find(self, name, selector, enabled=False):
        elements = self._js('''
            const [name, selector, enabled] = arguments
            return [...document.querySelectorAll(selector)].filter(el => {
              if (!el.checkVisibility({visibilityProperty: true}) || !el.getClientRects().length) return false
              if (enabled && el.matches(':disabled')) return false
              const label = el.getAttribute('aria-label') || el.labels?.[0]?.innerText || el.innerText
              return label?.trim() === name
            })
        ''', name, selector, enabled)
        self.assertLessEqual(len(elements), 1, f'多个控件匹配：{name}')
        return elements[0] if elements else None

    def click(self, name):
        button = self._wait(name, lambda: self._find(name, 'button', True))
        element = button['element-6066-11e4-a52e-4f735466cecf']
        self._call(f'/element/{element}/click', {})

    def value(self, name):
        field = self._wait(
            name,
            lambda: self._find(name, 'input:not([type=radio]):not([type=checkbox]),textarea,select'),
        )
        return self._js('return arguments[0].value', field)

    def fill(self, name, text, *, expected_value=None):
        field = self._wait(
            name,
            lambda: self._find(name, 'input:not([type=radio]):not([type=checkbox]),textarea', True),
        )
        self._js('''
            const [field, value] = arguments
            if (field.readOnly) throw Error('只读控件')
            field.focus()
            field.value = value
            field.dispatchEvent(new Event('input', {bubbles:true}))
            field.dispatchEvent(new Event('change', {bubbles:true}))
            field.blur()
        ''', field, text)
        if expected_value is None:
            self.assertEqual(self.value(name), text)
        else:
            self._wait(f'{name} 回显 {expected_value}', lambda: self.value(name) == expected_value)

    def choose(self, name):
        radio = self._wait(name, lambda: self._find(name, 'input[type=radio]', True))
        element = radio['element-6066-11e4-a52e-4f735466cecf']
        self._call(f'/element/{element}/click', {})

    def click_prefix(self, prefix):
        def find():
            elements = self._js('''
                const prefix = arguments[0]
                return [...document.querySelectorAll('button')].filter(el => {
                  if (!el.checkVisibility({visibilityProperty: true}) || !el.getClientRects().length) return false
                  if (el.matches(':disabled')) return false
                  const label = (el.getAttribute('aria-label') || el.innerText || '').trim()
                  return label.startsWith(prefix)
                })
            ''', prefix)
            self.assertLessEqual(len(elements), 1, f'多个按钮以前缀匹配：{prefix}')
            return elements[0] if elements else None

        button = self._wait(f'按钮前缀 {prefix}', find)
        element = button['element-6066-11e4-a52e-4f735466cecf']
        self._call(f'/element/{element}/click', {})

    def click_version_item(self, index):
        def find():
            return self._js('''
                const menu = document.querySelector('#article-version-menu')
                if (!menu || menu.getBoundingClientRect().height <= 20) return null
                const items = [...menu.querySelectorAll('.version-item')]
                return items[arguments[0]] || null
            ''', index)

        item = self._wait(f'历史版本项 #{index}', find)
        element = item['element-6066-11e4-a52e-4f735466cecf']
        self._call(f'/element/{element}/click', {})

    def page_text(self):
        return self._js('return document.body.innerText')

    def wait_text(self, *snippets, timeout=10):
        return self._wait(
            '页面文本 ' + ' / '.join(snippets),
            lambda: (text := self.page_text()) if all(s in self.page_text() for s in snippets) else '',
            timeout=timeout,
        )

    def alert(self):
        return self._wait('页面错误提示', lambda: self._js('''
            return [...document.querySelectorAll('[role="alert"]')]
              .find(el => el.getClientRects().length)?.innerText || ''
        '''))

    def wait_hidden(self, name):
        self._wait(f'{name} 隐藏', lambda: not self._find(name, 'button,input,textarea,select'))

    @contextmanager
    def observe(self, command):
        result = SimpleNamespace()
        self._js('''
            if (window.e2eObservation) throw Error('不支持嵌套 observe')
            window.e2eObservation = {command: arguments[0], count: 0}
        ''', command)
        try:
            yield result
            self._wait(command + ' 返回', lambda: self._js('return !!window.e2eObservation.response'))
            call = self._js('return window.e2eObservation')
            self.assertEqual(call['count'], 1, f'{command} 调用次数异常')
            response = call['response']
            payload = response['value']
            self.assertIsInstance(payload, dict, f'{command} 未返回 JSON 业务响应')
            self.assertEqual(response['resolved'], payload['code'] == 200, f'{command} 返回通道错误')
            result.args = call['args']
            result.ok = response['resolved']
            result.data = payload['data']
            result.error = None if result.ok else payload['message']
        finally:
            self._js('delete window.e2eObservation')

    def drag_horizontal(self, element, positions):
        """Drag from the element center through viewport X coordinates with a real pointer."""
        x, y = self._js('''
            const r = arguments[0].getBoundingClientRect()
            return [Math.round(r.left + r.width / 2), Math.round(r.top + r.height / 2)]
        ''', element)
        self._call('/actions', {'actions': [{
            'type': 'pointer', 'id': 'mouse', 'parameters': {'pointerType': 'mouse'},
            'actions': [
                {'type': 'pointerMove', 'x': x, 'y': y, 'duration': 0},
                {'type': 'pointerDown', 'button': 0},
                *({'type': 'pointerMove', 'x': round(pos), 'y': y, 'duration': 32} for pos in positions),
                {'type': 'pointerUp', 'button': 0},
            ],
        }]})

    def resize_window(self, width, height):
        return self._call('/window/rect', {'width': width, 'height': height})

    def screenshot(self, name):
        self.assertRegex(name, r'^[a-zA-Z0-9_-]+$')
        # IPC/DOM can settle before WebKit presents the new platform or decoded image.
        self._call('/execute/async', {
            'args': [],
            'script': 'requestAnimationFrame(() => requestAnimationFrame(() => arguments[0](true)))',
        })
        folder = DESKTOP / '.local/e2e-screenshots'
        folder.mkdir(parents=True, exist_ok=True)
        path = folder / f'{self.id()}-{name}.png'
        path.write_bytes(base64.b64decode(self._call('/screenshot'), validate=True))
        print(f'截图：{path}', flush=True)
        return path
