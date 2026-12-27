import base64
import hashlib
import json
import socket
import struct
import threading

from app import AppTest, DESKTOP

URL = "https://x.com/toolnotes/status/123456789"
PNG_B64 = base64.b64encode((DESKTOP / "src-tauri/icons/icon.png").read_bytes()).decode()
GIF_B64 = "R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7"


def _ws_recv(conn):
    header = b""
    while len(header) < 2:
        chunk = conn.recv(2 - len(header))
        if not chunk:
            return None
        header += chunk
    masked = (header[1] & 0x80) != 0
    length = header[1] & 0x7F
    if length == 126:
        length = struct.unpack("!H", conn.recv(2))[0]
    elif length == 127:
        length = struct.unpack("!Q", conn.recv(8))[0]
    mask = conn.recv(4) if masked else b""
    payload = b""
    while len(payload) < length:
        chunk = conn.recv(length - len(payload))
        if not chunk:
            return None
        payload += chunk
    if masked:
        payload = bytes(b ^ mask[i % 4] for i, b in enumerate(payload))
    return payload.decode("utf-8")


def _ws_send(conn, text):
    data = text.encode("utf-8")
    size = len(data)
    if size < 126:
        frame = bytes([0x81, size])
    elif size < 65536:
        frame = struct.pack("!BBH", 0x81, 126, size)
    else:
        frame = struct.pack("!BBQ", 0x81, 127, size)
    conn.sendall(frame + data)


class _MockCdp:
    """Loopback synthetic CDP responder. Never talks to real browsers or X."""

    def __init__(self, responses):
        self._responses = list(responses)
        self._sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self._sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self._sock.bind(("127.0.0.1", 0))
        self._sock.listen(8)
        self.port = self._sock.getsockname()[1]
        self._stopped = False
        threading.Thread(target=self._serve, daemon=True).start()

    @property
    def url(self):
        return f"http://127.0.0.1:{self.port}"

    def _serve(self):
        index = 0
        while not self._stopped and index < len(self._responses):
            try:
                self._sock.settimeout(1.0)
                conn, _ = self._sock.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            req = conn.recv(4096).decode("utf-8", errors="ignore")
            if "upgrade: websocket" not in req.lower():
                body = json.dumps({
                    "Browser": "Chrome/156",
                    "Protocol-Version": "1.3",
                    "webSocketDebuggerUrl": f"ws://127.0.0.1:{self.port}/devtools/browser/session",
                })
                conn.sendall(
                    f"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n"
                    f"Content-Length: {len(body)}\r\nConnection: close\r\n\r\n{body}".encode()
                )
                conn.close()
                continue
            key = ""
            for line in req.split("\r\n"):
                if line.lower().startswith("sec-websocket-key:"):
                    key = line.split(":", 1)[1].strip()
            accept = base64.b64encode(
                hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()
            ).decode()
            conn.sendall(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n"
                f"Connection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n".encode()
            )
            row = self._responses[index]
            index += 1
            while True:
                raw = _ws_recv(conn)
                if raw is None:
                    break
                msg = json.loads(raw)
                method = msg["method"]
                params = msg.get("params", {})
                if method == "Target.createTarget":
                    result = {"targetId": "owned"}
                elif method == "Target.attachToTarget":
                    result = {"sessionId": "own-session"}
                elif method == "Network.enable":
                    result = {}
                elif method == "Page.navigate":
                    result = {"frameId": "frame", "loaderId": "loader"}
                elif method == "Page.getFrameTree":
                    result = {"frameTree": {"frame": {"url": URL, "loaderId": "loader"}}}
                elif method == "Page.createIsolatedWorld":
                    result = {"executionContextId": 3}
                elif method == "Runtime.evaluate":
                    expr = params.get("expression", "")
                    if "maxBytes" in expr and "download" in row:
                        result = {"result": {"value": row["download"]}}
                    else:
                        result = {"result": {"value": row}}
                elif method == "Page.captureScreenshot":
                    result = {"data": "/9j/2Q=="}
                elif method == "Target.closeTarget":
                    result = {"success": True}
                else:
                    raise RuntimeError(f"unexpected CDP method: {method}")
                _ws_send(conn, json.dumps({"id": msg["id"], "result": result}))
                if method == "Target.closeTarget":
                    break
            conn.close()

    def close(self):
        self._stopped = True
        self._sock.close()


def _article_v1():
    return {
        "url": URL,
        "published": "2026-12-18T09:20:00Z",
        "title": "用 AI 整理会议录音",
        "complete": True,
        "body": "第一版正文内容：提取负责人与截止时间。",
        "cover": "https://pbs.twimg.com/media/NEW_C1?format=png&name=small",
        "metrics": {"原始互动": "17 replies, 8 reposts, 82 likes, 109 bookmarks, 3580 views"},
        "blocks": [
            {"type": "text", "text": "第一版正文内容：提取负责人与截止时间。"},
            {"type": "image", "url": "https://pbs.twimg.com/media/NEW_I1?format=png&name=small"},
        ],
        "links": [],
        "download": {"data": PNG_B64},
    }


def _article_v2():
    return {
        "url": URL,
        "published": "2026-12-18T09:20:00Z",
        "title": "用 AI 把会议录音整理成待办清单",
        "complete": True,
        "body": "第二版更新正文：补充无截止日期任务单独列出。",
        "cover": "https://pbs.twimg.com/media/NEW_C2?format=gif&name=small",
        "metrics": {"原始互动": "999 views"},
        "blocks": [
            {"type": "text", "text": "第二版更新正文：补充无截止日期任务单独列出。"},
            {"type": "image", "url": "https://pbs.twimg.com/media/NEW_I2?format=gif&name=small"},
        ],
        "links": [],
        "download": {"data": GIF_B64},
    }


def _status(post_id, *, article=False, sec=1_795_000_000):
    row = {
        "type": "status", "provider": "twitter", "id": post_id,
        "url": f"https://x.com/toolnotes/status/{post_id}",
        "created_timestamp": sec, "author": {"screen_name": "toolnotes", "name": "工具笔记"},
        "text": "模拟短文正文",
    }
    if article:
        row["article"] = {"id": "989"}
    return row


class TestResync(AppTest):
    use_fxembed_fixture = True
    def _seed_initial_article(self, responses):
        cdp = _MockCdp(responses)
        self.addCleanup(cdp.close)

        self.click_prefix("采集任务")
        self.click("采集配置")
        self.choose("Docker 浏览器")
        self.fill("Docker 浏览器 CDP 地址", cdp.url)
        with self.observe("save_collection_settings") as saved:
            self.click("保存配置")
        self.assertTrue(saved.ok, saved.error)
        self.wait_text("配置已保存并生效")

        self.click_prefix("关注管理")
        self.assertFalse(self._js('return !!document.querySelector("dialog[open]")'))
        self.click("＋ 添加关注")
        self.fill("主页链接", "https://x.com/toolnotes")
        self.wait_text("toolnotes")
        self.fill("昵称", "工具笔记")
        with self.observe("follow") as followed:
            self.click("保存")
        self.assertTrue(followed.ok, followed.error)
        self.wait_hidden("保存")
        self.wait_text("@toolnotes")

        self.click_prefix("采集任务")
        self.click("当前任务")
        self.click("＋ 发起采集")
        self.click("粘贴链接")
        self.fill("原帖链接", URL)
        self.fxembed["/2/status/123456789"] = {"code": 200, "status": _status("123456789", article=True)}
        with self.observe("collect_content") as collected:
            self.click("开始采集")
        self.assertEqual(collected.args["request"], {"mode": "link", "url": URL})
        self.assertTrue(collected.ok, collected.error)
        self.assertEqual(collected.data["id"], "123456789")
        self.assertFalse(collected.data["existing"])

        self.wait_text("第一版正文内容：提取负责人与截止时间。", "最新版本", "历史 (1)")
        self.assertNotIn("删除文章", self.page_text())

    def test_resync_and_switch_history(self):
        self._seed_initial_article([_article_v1(), _article_v2()])

        with self.observe("resync_article") as resynced:
            self.click("重新同步")
        self.assertTrue(resynced.ok, resynced.error)
        self.assertEqual(resynced.args["id"], "123456789")
        versions = resynced.data["versions"]
        self.assertEqual(len(versions), 2)
        self.assertTrue(versions[0]["isLatest"])
        self.assertFalse(versions[1]["isLatest"])
        v2_id = versions[0]["versionId"]
        v1_id = versions[1]["versionId"]
        self.assertEqual(resynced.data["article"]["title"], "用 AI 把会议录音整理成待办清单")

        text = self.wait_text(
            "用 AI 把会议录音整理成待办清单",
            "第二版更新正文：补充无截止日期任务单独列出。",
            "历史 (2)",
            "重新同步成功",
            "1 / 1 篇",
        )
        self.assertIn("3,580", text)

        self.click_prefix("历史 (2)")
        self.wait_text("✓ 正在查看", "最新")
        self.screenshot("resync-history-menu")

        with self.observe("get_article_version") as older:
            self.click_version_item(1)
        self.assertTrue(older.ok, older.error)
        self.assertEqual(older.args, {"id": "123456789", "versionId": v1_id})
        self.assertEqual(older.data["title"], "用 AI 整理会议录音")
        text = self.wait_text(
            "历史版本",
            "回到最新",
            "历史版本只读",
            "第一版正文内容：提取负责人与截止时间。",
        )
        self.assertIn("3,580", text)
        self.screenshot("resync-historical-view")

        with self.observe("get_article_version") as back:
            self.click("回到最新")
        self.assertTrue(back.ok, back.error)
        self.assertEqual(back.args, {"id": "123456789", "versionId": v2_id})
        self.wait_text("最新版本", "第二版更新正文：补充无截止日期任务单独列出。")

    def test_resync_adds_format_to_new_version_only(self):
        update = _article_v2()
        lines = [
            {'kind': 'heading1', 'runs': [{'text': '任务清单'}]},
            {'kind': 'paragraph', 'runs': [
                {'text': '😀负责人', 'bold': True, 'italic': True},
                {'text': '参考文档', 'link': 'https://example.org/docs'},
                {'text': '旧地址', 'link': 'javascript:alert(1)', 'strike': True}]},
            {'kind': 'ordered', 'runs': [{'text': '确定负责人'}]},
            {'kind': 'ordered', 'runs': [{'text': '补截止日期'}]},
            {'kind': 'quote', 'runs': [{'text': '待确认'}]},
            {'kind': 'divider', 'runs': []},
            {'kind': 'code', 'runs': [{'text': 'if overdue:\n    print("<img src=x>")'}]},
            {'kind': 'tableHeader', 'runs': [{'text': '任务'}, {'text': '状态'}]},
            {'kind': 'tableRow', 'runs': [{'text': '跟进'}, {'text': '进行中'}]},
        ]
        update['body'] = '\n'.join(''.join(r['text'] for r in line['runs']) for line in lines)
        update['blocks'][0].update(text=update['body'], format=lines)
        self._seed_initial_article([_article_v1(), update])
        with self.observe('resync_article') as resynced:
            self.click('重新同步')
        self.assertTrue(resynced.ok, resynced.error)
        self.wait_text('重新同步成功', '历史 (2)', '任务清单')
        check = '''
            const root = document.querySelector('.article-text');
            return [root.querySelector('h2').textContent, root.querySelector('em strong').textContent,
                    root.querySelector('button').title, root.querySelector('s').textContent,
                    root.querySelectorAll('ol > li').length, root.querySelector('blockquote').textContent,
                    root.querySelector('pre code').textContent, root.querySelector('td:last-child').textContent,
                    root.querySelectorAll('hr').length, root.querySelectorAll('img,a,script').length,
                    root.querySelectorAll('button').length];
        '''
        expected = ['任务清单', '😀负责人', '点击复制链接：https://example.org/docs', '旧地址',
                    2, '待确认', 'if overdue:\n    print("<img src=x>")', '进行中', 1, 0, 1]
        self.assertEqual(self._js(check), expected)
        self.click('展开阅读')
        self.assertEqual(self._js(check), expected)
        self.click('历史 (2)')
        self.click_version_item(1)
        self.wait_text('历史版本只读', '第一版正文内容：提取负责人与截止时间。')
        self.assertFalse(self._js("return !!document.querySelector('.article-text')"))
        self.click('回到最新')
        self.wait_text('最新版本', '任务清单')
        self.assertEqual(self._js(check), expected)

    def test_resync_deleted_post_in_expanded_reader_preserves_local_article(self):
        self._seed_initial_article([
            _article_v1(),
            {"error": "原帖已删除，未新增版本，本地文章已保留"},
        ])

        self.click("展开阅读")
        self.wait_text("返回列表", "重新同步", "历史 (1)")

        with self.observe("resync_article") as failed:
            self.click("重新同步")
        self.assertFalse(failed.ok)
        self.assertIn("原帖已删除", failed.error)
        self.assertIn("原帖已删除", self.alert())

        text = self.page_text()
        self.assertIn("历史 (1)", text)
        self.assertIn("用 AI 整理会议录音", text)
        self.assertIn("第一版正文内容：提取负责人与截止时间。", text)
        self.screenshot("resync-expanded-deleted")
