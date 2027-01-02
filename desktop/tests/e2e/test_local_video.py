"""真实 Tauri 预览和历史切换；用合成视频，不访问 X 或任何已有归档。"""
from contextlib import closing
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
import re
import sqlite3
import subprocess
import threading
from unittest.mock import patch
from urllib.error import HTTPError
from urllib.request import Request

from app import AppTest, LOCAL
from linux_tray import is_hidden, main_window_id, request_close, tray_watcher


def _seed_library(home, large=False):
    # 只打开当前 E2E 用例的临时库，文件不存在或有多个时直接失败。
    database, = home.glob('.tmp*/library.sqlite')
    root = home / '本地归档'
    sources = [
        ('最新', 'webm', '640x360' if large else '320x180'),
        ('历史', 'mp4', '576x320' if large else '240x136'),
    ]
    for folder, ext, size in sources:
        target = root / folder / '视频' / f'001.{ext}'
        target.parent.mkdir(parents=True)
        # Generate timed frames throughout both files, not padded containers.
        filters = ['-vf', 'noise=alls=25:allf=t:all_seed=243'] if large else []
        encoder = (['-c:v', 'libvpx', '-deadline', 'realtime', '-cpu-used', '8', '-b:v', '10M', '-crf', '6']
                   if ext == 'webm' else
                   ['-c:v', 'libx264', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p', '-movflags', '+faststart'])
        subprocess.run([
            'ffmpeg', '-loglevel', 'error', '-nostdin', '-filter_threads', '2', '-f', 'lavfi', '-i',
            f'testsrc2=s={size}:r=25:d={70 if large else 8}', *filters, *encoder,
            '-g', '25', '-threads', '4', str(target),
        ], check=True, timeout=30)
    with closing(sqlite3.connect(database.as_uri() + '?mode=rw', uri=True)) as db, db:
        db.execute('PRAGMA foreign_keys = ON')
        db.execute('''INSERT INTO articles (article_id,source_url,author_handle,author_name,
                    title,body,content_state,archive_root,relative_dir)
                    VALUES ('101','https://x.com/demo/status/101','@demo','演示作者',
                            '视频预览','', 'full', ?, '最新')''', (str(root),))
        db.execute("INSERT INTO blocks (article_id,position,kind,relative_file) "
                   "VALUES ('101',0,'video','视频/001.webm')")
        db.execute("INSERT INTO blocks (article_id,position,kind,missing_reason) "
                   "VALUES ('101',1,'video','未取得媒体地址')")
        for folder in ['历史', '最新']:
            version = db.execute('''INSERT INTO article_versions (article_id,source_url,
                                author_handle,author_name,title,body,content_state,archive_root,relative_dir)
                                SELECT article_id,source_url,author_handle,author_name,title,body,
                                       content_state,archive_root,? FROM articles''', (folder,)).lastrowid
            db.execute('''INSERT INTO article_version_blocks (version_id,position,kind,relative_file,missing_reason)
                          SELECT ?,position,kind,
                            CASE WHEN ? = '历史' AND position=0 THEN '视频/001.mp4' ELSE relative_file END,
                            missing_reason FROM blocks''', (version, folder))
        db.execute("UPDATE articles SET current_version_id=? WHERE article_id='101'", (version,))
        db.execute('''INSERT INTO articles (article_id,source_url,author_handle,author_name,
                    title,body,content_state,archive_root,relative_dir)
                    VALUES ('102','https://x.com/demo/status/102','@demo','演示作者',
                            '下一篇','纯文本正文', 'full', ?, '纯文本')''', (str(root),))
        db.execute("INSERT INTO blocks (article_id,position,kind,text_content) "
                   "VALUES ('102',0,'text','纯文本正文')")
    return root


class LocalVideoTestCase(AppTest):
    def _open(self, large=False):
        root = _seed_library(self.home, large)
        self._js('location.reload()')
        self.wait_text('视频预览', '历史 (2)', '未取得媒体地址，未保存到本地。')
        return root

    def _play(self, width):
        self.assertFalse(self._js("return !!document.querySelector('article video[src]')"))
        self.click('播放视频')
        self._wait('视频已解码并开始播放', lambda: self._js('''
            const v = document.querySelector('article video');
            return v && !v.paused && v.currentTime > 0.1 && v.videoWidth > 0;
        '''))
        controls, local, actual_width, url = self._js('''
            const v = window.playingVideo = document.querySelector('article video');
            return [v.controls, v.src.startsWith('http://127.0.0.1:'), v.videoWidth, v.src];
        ''')
        self.assertEqual([controls, local, actual_width], [True, True, width])
        self.assertEqual(self._status(url), 200)
        return url

    @staticmethod
    def _status(url):
        try:
            with LOCAL.open(Request(url, method='HEAD'), timeout=3) as response:
                return response.status
        except HTTPError as response:
            response.close()
            return response.code

class TestLocalVideo(LocalVideoTestCase):
    def _seek_and_speed(self):
        self._js('playingVideo.pause(); playingVideo.currentTime = 52')
        self._wait('跳到第 52 秒', lambda: self._js('''
            return playingVideo.paused && !playingVideo.seeking && Math.abs(playingVideo.currentTime - 52) < 0.1
        '''))
        self._js('''
            const selector = document.querySelector('select[aria-label="播放倍速"]');
            selector.value = '2';
            selector.dispatchEvent(new Event('change', {bubbles: true}));
        ''')
        self.assertEqual(self._js('return playingVideo.playbackRate'), 2)
        self._js('void playingVideo.play().catch(() => {})')
        self._wait('恢复播放且未跳到结尾', lambda: self._js('''
            return !playingVideo.paused && playingVideo.currentTime > 53 && playingVideo.currentTime < 58
        '''))
        self._js('playingVideo.playbackRate = 1.25')
        self._wait('同步原生控件倍速', lambda: self.value('播放倍速') == '1.25')

    def test_play_large_webm_and_historical_mp4(self):
        root = self._open(large=True)
        for video in ('最新/视频/001.webm', '历史/视频/001.mp4'):
            self.assertGreater((root / video).stat().st_size, 32 * 1024 * 1024)
        self._wait('已加载首帧', lambda: self._js('''
            return document.querySelector('article img[alt="视频首帧"]')?.naturalWidth > 0
        '''))
        latest = self._play(640)
        self._seek_and_speed()
        self.click('历史 (2)')
        self.click_version_item(1)
        self.wait_text('回到最新')
        self.assertTrue(self._js('return playingVideo.paused && !playingVideo.isConnected'))
        self._wait('切换历史后撤销最新版地址', lambda: self._status(latest) == 404)
        past = self._play(576)
        self._seek_and_speed()
        self._js('''
            playingVideo.dispatchEvent(new KeyboardEvent('keydown', {key: 'ArrowDown', bubbles: true}));
        ''')
        self.assertTrue(self._js('return playingVideo.isConnected'))
        self._js("document.querySelector('td[title=下一篇]').click()")
        self.wait_text('纯文本正文')
        self.assertTrue(self._js('return playingVideo.paused && !playingVideo.isConnected'))
        self._wait('切换文章后撤销历史版地址', lambda: self._status(past) == 404)

    def test_pause_during_startup_and_leave_library(self):
        self._open()
        self._js('''
            document.addEventListener('play', e => e.target.pause(), {capture: true, once: true});
        ''')
        self.click('播放视频')
        self._wait('暂停不应销毁播放器', lambda: self._js('''
            const v = document.querySelector('article video');
            return v && v.paused && v.readyState >= 2;
        '''))
        url = self._js('''
            window.playingVideo = document.querySelector('article video');
            void playingVideo.play().catch(() => {});
            return playingVideo.src;
        ''')
        self._wait('继续播放', lambda: self._js('return playingVideo.currentTime > 0.1'))
        self.click_prefix('采集任务')
        self._wait('离开素材库后停止播放', lambda: self._js('return playingVideo.paused && !playingVideo.isConnected'))
        self._wait('离开素材库后撤销播放地址', lambda: self._status(url) == 404)

    def test_completed_playbacks_release_grants_for_replay_and_paused_player_can_be_closed(self):
        self._open()
        seen = set()
        # More than the server's grant limit without leaving this article.
        for _ in range(17):
            url = self._play(320)
            self.assertNotIn(url, seen)
            seen.add(url)
            self._js('playingVideo.currentTime = playingVideo.duration - 0.2')
            self._wait('自然播放结束后关闭播放器', lambda: self._js('''
                return !playingVideo.isConnected && !playingVideo.hasAttribute('src')
            '''))
            self._wait('播放结束后授权失效', lambda: self._status(url) == 404)

        url = self._play(320)
        self._js('playingVideo.pause()')
        self.assertEqual(self._status(url), 200)
        self.assertTrue(self._js('return playingVideo.isConnected && playingVideo.paused'))
        self.click('关闭播放器')
        self._wait('主动关闭后授权失效', lambda: self._status(url) == 404)
        self.assertTrue(self._js("return !playingVideo.isConnected && !playingVideo.hasAttribute('src')"))
        self.assertNotEqual(self._play(320), url)

    def test_decode_failure_revokes_grant_and_leaves_external_fallback(self):
        root = self._open()
        (root / '最新/视频/001.webm').write_bytes(b'\x1a\x45\xdf\xa3\x87\x42\x82\x84webm' + bytes(256))
        self._js("window.e2eObservation = { command: 'start_article_video', count: 0 }")
        self.click('播放视频')
        self.wait_text('无法在工作台内播放此视频。', '用外部播放器打开')
        self.assertEqual(self._js('return window.e2eObservation.count'), 1)
        url = self._js('return window.e2eObservation.response.value.data.url')
        self._wait('解码失败后撤销播放地址', lambda: self._status(url) == 404)

    def test_reload_revokes_grant(self):
        self._open()
        url = self._play(320)
        self._js('location.reload()')
        self.wait_text('视频预览', '历史 (2)')
        self.assertFalse(self._js("return !!document.querySelector('article video[src]')"))
        self._wait('页面重载后撤销原播放地址', lambda: self._status(url) == 404)

    def test_removed_file(self):
        root = self._open()
        (root / '最新/视频/001.webm').unlink()
        self.click('播放视频')
        self.wait_text('无法读取本地视频')
        self.assertNotIn('用外部播放器打开', self.page_text())
        self.assertFalse(self._js("return !!document.querySelector('article video[src]')"))
        self.click('历史 (2)')
        self.click_version_item(1)
        self._play(240)


class TestOnlineArticleVideo(LocalVideoTestCase):
    def test_online_video_requests_only_on_click_and_can_replay_after_failure(self):
        root = self._open()
        self._js("document.querySelector('td[title=下一篇]').click()")
        self.wait_text('纯文本正文')
        database, = self.home.glob('.tmp*/library.sqlite')
        with closing(sqlite3.connect(database.as_uri() + '?mode=rw', uri=True)) as db, db:
            db.execute('''UPDATE blocks SET relative_file=NULL,
                          source_url='https://video.twimg.com/fixture/video.webm?token=secret',
                          missing_reason='视频大小 116.6 MiB，超过同步上限 32 MiB'
                          WHERE article_id='101' AND position=0''')
            db.execute('''UPDATE article_version_blocks SET relative_file=NULL,
                          source_url='https://video.twimg.com/fixture/video.webm?token=secret',
                          missing_reason='视频大小 116.6 MiB，超过同步上限 32 MiB'
                          WHERE position=0 AND version_id=(SELECT current_version_id FROM articles WHERE article_id='101')''')
            db.execute("UPDATE blocks SET source_url='https://video.twimg.com.example.com/video.mp4' "
                       "WHERE article_id='101' AND position=1")
        fixture = (root / '最新/视频/001.webm').read_bytes()
        (root / '最新/视频/001.webm').unlink()
        requests = []
        available = threading.Event()

        class Media(BaseHTTPRequestHandler):
            def do_GET(self):
                requests.append(self.path)
                if not available.is_set():
                    self.send_error(410)
                    return
                start, end = 0, len(fixture) - 1
                if header := self.headers.get('Range'):
                    match = re.fullmatch(r'bytes=(\d+)-(\d*)', header)
                    if not match:
                        self.send_error(416)
                        return
                    start = int(match[1])
                    if match[2]:
                        end = min(end, int(match[2]))
                    self.send_response(206)
                    self.send_header('Content-Range', f'bytes {start}-{end}/{len(fixture)}')
                else:
                    self.send_response(200)
                body = fixture[start:end + 1]
                self.send_header('Content-Type', 'video/webm')
                self.send_header('Content-Length', str(len(body)))
                self.send_header('Accept-Ranges', 'bytes')
                self.send_header('Cache-Control', 'no-store')
                self.end_headers()
                try:
                    self.wfile.write(body)
                except (BrokenPipeError, ConnectionResetError):
                    pass

            def log_message(self, *args):
                pass

        server = self.enterContext(ThreadingHTTPServer(('127.0.0.1', 0), Media))
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.shutdown)
        # Real native playback, with the validated CDN URL mapped to a local response.
        # Install the observer before showing the online block (no real CDN traffic).
        self._js('''
            const route = arguments[0];
            const src = Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype, 'src');
            window.onlineAssignments = [];
            Object.defineProperty(HTMLMediaElement.prototype, 'src', {
              ...src, set(url) {
                if (url.startsWith('https:')) {
                  window.onlineAssignments.push(url);
                  src.set.call(this, route);
                } else {
                  src.set.call(this, url);
                }
              }
            });
            window.e2eArticleVideoCalls = [];
            document.querySelector('td[title=视频预览]').click();
        ''', f'http://127.0.0.1:{server.server_port}/fixture.webm')
        self.wait_text('历史 (2)', '在线视频', '视频大小 116.6 MiB，超过同步上限 32 MiB，未保存到本地。')
        self.assertEqual(self._js('return window.e2eArticleVideoCalls'), [])
        self.assertFalse(self._js("return !!document.querySelector('article video, article .article-video img')"))
        self.assertEqual(self._js('return onlineAssignments'), [])
        self.assertEqual(requests, [])
        self.assertEqual(self._js('''
            return [...document.querySelectorAll('article .article-video')].map(el =>
              el.querySelector('button')?.innerText.trim())
        '''), ['播放在线视频', '打开原帖'])
        self.click('播放在线视频')
        self.wait_text('无法播放在线视频，可重试或打开原帖。')
        self.assertGreater(len(requests), 0)
        self.assertNotIn('用外部播放器打开', self.page_text())
        self.assertEqual(self._js('return onlineAssignments'), ['https://video.twimg.com/fixture/video.webm'])
        self.assertEqual(self._js('return window.e2eArticleVideoCalls'), [])

        available.set()
        self.click('播放在线视频')
        self._wait('在线播放失败后可重新播放', lambda: self._js('''
            const v = document.querySelector('article video');
            return v && v.controls && !v.paused && v.currentTime > 0.1;
        '''))
        self._js('window.online = document.querySelector("article video"); online.pause()')
        self.assertTrue(self._js('return online.isConnected && online.paused && online.hasAttribute("src")'))
        self._js('window.dispatchEvent(new Event("window-hidden-to-tray"))')
        self._wait('托盘通知卸载在线视频', lambda: self._js('''
            return online.paused && !online.isConnected && !online.hasAttribute('src');
        '''))
        self.click('播放在线视频')
        self._wait('从托盘恢复可重新打开播放器', lambda: self._js('''
            window.online = document.querySelector('article video');
            return online && !online.paused;
        '''))
        self.click('关闭播放器')
        self._wait('主动关闭卸载在线视频', lambda: self._js('return !online.isConnected && !online.hasAttribute("src")'))
        self.click('播放在线视频')
        self._wait('关闭后可重开', lambda: self._js('''
            window.online = document.querySelector('article video');
            return online && !online.paused;
        '''))
        self.click('历史 (2)')
        self.click_version_item(1)
        self.wait_text('回到最新', '本地视频')
        self.assertTrue(self._js('return online.paused && !online.isConnected && !online.hasAttribute("src")'))
        self.assertFalse(self._js('return window.e2eArticleVideoCalls.some(command => command !== "get_article_video_poster")'))
        self.assertFalse((root / '最新/视频/001.webm').exists())
        self._play(240)


class TestLocalVideoTray(LocalVideoTestCase):
    def setUp(self):
        address, ready, self.activate_tray = self.enterContext(tray_watcher())
        with patch.dict(os.environ, {'DBUS_SESSION_BUS_ADDRESS': address}):
            super().setUp()
        self._wait('注册隔离托盘服务', ready)

    def test_close_to_tray_unloads_video_and_restore_allows_replay(self):
        self.click_prefix('系统设置')
        with self.observe('update_window_settings') as saved:
            self.click('关闭窗口时最小化到托盘')
        self.assertEqual(saved.data, {'closeToTray': True, 'floatYoutubePlayback': True})
        self._open()
        url = self._play(320)
        self._js("window.addEventListener('pagehide', () => { window.readerUnloaded = true })")
        window = main_window_id()
        request_close(window)
        self._wait('主窗口隐藏至托盘', lambda: is_hidden(window))
        self._wait('隐藏后撤销地址', lambda: self._status(url) == 404)
        self._wait('隐藏后清理前端原生播放器', lambda: self._js('''
            return playingVideo.paused && !playingVideo.isConnected && !playingVideo.hasAttribute('src')
        '''))
        self.activate_tray()
        self._wait('从托盘恢复主窗口', lambda: not is_hidden(window))
        self.assertFalse(self._js('return !!window.readerUnloaded'))
        self.assertNotIn('无法在工作台内播放此视频', self.page_text())
        self.assertNotEqual(self._play(320), url)
