"""Control a real desktop channel run at deterministic local ytd call boundaries."""
from contextlib import closing
import os
from pathlib import Path
import sqlite3
import tempfile
from unittest.mock import patch

from app import AppTest

# Desktop E2E runs the real timers: requests are up to 8 seconds apart,
# a channel switch takes up to 20 seconds, and cooldowns up to 69, 207 and 345 seconds.
REQUEST_GAP_MAX = 8
CHANNEL_SWITCH_TIMEOUT = 25
RESTRICTION_PAUSE_TIMEOUT = 69 + 207 + 345 + 10

# Each list call is held until the test has observed the matching desktop control response.
LIST = '''#!/usr/bin/python3
from datetime import date
import json, os, sys, time
from pathlib import Path
home = Path(os.environ['SOCIAL_E2E_HOME'])
command, url, *args = sys.argv[1:]
video = url[-11:]
channel = 'UC' + 'A' * 22

def wait_for(name):
    end = time.monotonic() + 20
    while not (home / name).exists():
        assert time.monotonic() < end
        time.sleep(.02)

if command == 'info':
    assert args == ['--json']
    if video == 'count000002':
        wait_for('continue-scan')
    print(json.dumps({'ok': True, 'data': {'id': video, 'channel_id': channel,
        'channel': '仓库样例', 'title': '归档版本 23', 'webpage_url': url, 'view_count': 8123,
        'upload_date': date.today().strftime('%Y%m%d'), 'live_status': 'not_live'}}))
    sys.exit(0)
if command == 'download':
    assert args[:2] == ['--transcript-only', '-o'] and args[-1] == '--json'
    marker = home / ('download-' + video)
    existed = marker.exists()
    marker.touch()
    failure = None
    if video.startswith('replay'):
        failure = 'unsupported_video'
    elif video == 'broken00001' and not existed:
        failure = 'metadata_timeout'
    elif video == 'count000002':
        wait_for('release-second-video')
    if failure:
        print(json.dumps({'ok': False, 'error': {'code': 'EXECUTION_FAILED', 'detail': failure}}))
        sys.exit(1)
    print(json.dumps({'ok': True, 'data': {'videoId': video, 'channelId': channel,
        'channelName': '仓库样例', 'title': video, 'url': url, 'publishedDate': date.today().isoformat(),
        'observedMs': int(time.time() * 1000), 'text': '真实计数测试逐字稿。'}}))
    sys.exit(0)
assert command == 'list' and args == ['--limit', '10', '--json']
name = url.split('@')[1].split('/')[0]
with (home / 'list-calls').open('a') as calls:
    print(name, file=calls)
(home / ('started-' + name)).touch()
if name == 'Restricted' and not (home / 'finish-Restricted').exists():
    print(json.dumps({'ok': False, 'error': {'code': 'EXECUTION_FAILED',
        'message': '平台限制了访问'}}))
    sys.exit(1)
if name != 'Count':
    wait_for('finish-' + name)
ids = {'Count': ('count000001', 'count000002', 'count000003'),
       'Restricted': ('restricted1',)}.get(name, ())
entries = [{'id': id, 'url': 'https://www.youtube.com/watch?v=' + id} for id in ids]
print(json.dumps({'ok': True, 'data': {'url': url, 'count': len(entries), 'entries': entries}}))
'''


class TestYoutubeControl(AppTest):
    def setUp(self):
        folder = self.enterContext(tempfile.TemporaryDirectory())
        cli = Path(folder) / 'ytd'
        cli.write_text(LIST)
        cli.chmod(0o700)
        with patch.dict(os.environ, PATH=folder + os.pathsep + os.environ['PATH']):
            super().setUp()

    def test_access_restriction_pauses_the_round_until_manual_continue(self):
        database, = self.home.glob('.tmp*/library.sqlite')
        with closing(sqlite3.connect(database)) as db, db:
            for name in ('Restricted', 'Next'):
                db.execute('''INSERT INTO followed_accounts(platform,handle,handle_key,display_name,
                    profile_url,is_following,collection_enabled) VALUES ('youtube',?,?,?,?,1,0)''',
                    (name, name.lower(), name, f'https://www.youtube.com/@{name}'))
        (self.home / 'finish-Next').touch()
        self.click_prefix('采集任务')
        self.click('YouTube')
        self.click('＋ 发起采集')
        self.wait_text('全部（2）')
        self.click('开始采集')
        self.wait_text('频道采集 · Restricted：YouTube 访问受限，具体原因未知。稍后将自动重试。')
        self.wait_text(
            '已暂停',
            '频道采集 · Restricted：YouTube 访问受限，具体原因未知。自动重试次数已用完，已入库的视频保留。请稍后点击「继续采集」。',
            '继续采集',
            timeout=RESTRICTION_PAUSE_TIMEOUT,
        )
        calls = self.home / 'list-calls'
        self.assertEqual(calls.read_text().splitlines(), ['Restricted'] * 4)
        self.assertFalse((self.home / 'started-Next').exists())
        with closing(sqlite3.connect(database)) as db:
            (task_id,), = db.execute("SELECT id FROM youtube_tasks WHERE status='running'").fetchall()
            self.assertEqual(db.execute('SELECT count(*) FROM youtube_videos').fetchone(), (0,))
        (self.home / 'finish-Restricted').touch()
        with self.observe('control_youtube') as resume:
            self.click('继续采集')
        self.assertTrue(resume.ok, resume.error)
        self.assertEqual(resume.args, {'taskId': task_id, 'action': 'continue'})
        # The resumed list request, info, and transcript all observe the request gap.
        self.wait_text('已归入历史记录', '已归档 1 条逐字稿',
                       timeout=CHANNEL_SWITCH_TIMEOUT + 3 * REQUEST_GAP_MAX)
        self.assertTrue((self.home / 'started-Next').exists())
        self.assertEqual(calls.read_text().splitlines(), ['Restricted'] * 5 + ['Next'])
        with closing(sqlite3.connect(database)) as db:
            self.assertEqual(db.execute('SELECT id,kind,trigger,status FROM youtube_tasks').fetchall(),
                             [(task_id, 'channels', 'manual', 'success')])
            self.assertEqual(db.execute('''SELECT target_name,status,automatic_retry,added
                FROM youtube_attempts WHERE task_id=? ORDER BY sequence''', (task_id,)).fetchall(),
                [('Restricted', 'success', 0, 1), ('Next', 'success', 0, 0)])
            self.assertEqual(db.execute('SELECT video_id,transcript FROM youtube_videos').fetchall(),
                             [('restricted1', '真实计数测试逐字稿。')])

    def test_running_archive_count_is_persisted_before_next_transcript_and_kept_on_stop(self):
        database, = self.home.glob('.tmp*/library.sqlite')
        with closing(sqlite3.connect(database)) as db, db:
            db.execute('''INSERT INTO followed_accounts(platform,handle,handle_key,display_name,
                profile_url,is_following,collection_enabled)
                VALUES ('youtube','Count','count','计数频道','https://www.youtube.com/@Count',1,0)''')
        self.click_prefix('采集任务')
        self.click('YouTube')
        self.click('＋ 发起采集')
        self.wait_text('全部（1）')
        self.click('开始采集')
        self.wait_text('检查频道，已发现 1 个视频', '本轮入库 0 条逐字稿')
        (self.home / 'continue-scan').touch()
        self.wait_text('检查频道，已发现 2 个视频')
        self.wait_text('已处理 0 / 3 个视频')
        self.wait_text('已处理 1 / 3 个视频', '本轮入库 1 条逐字稿')
        self._wait('第二条正在取得逐字稿', (self.home / 'download-count000002').exists)
        self.wait_text('已处理 1 / 3 个视频', '本轮入库 1 条逐字稿')
        with closing(sqlite3.connect(database)) as db:
            self.assertEqual(db.execute('SELECT status,added FROM youtube_attempts').fetchall(), [('running', 1)])
            self.assertEqual(db.execute('SELECT video_id FROM youtube_videos').fetchall(), [('count000001',)])
        with self.observe('control_youtube') as stop:
            self.click('终止采集')
        self.assertTrue(stop.ok, stop.error)
        (self.home / 'release-second-video').touch()
        self.wait_text('本轮已终止', '归档 2 条逐字稿')
        self.assertFalse((self.home / 'download-count000003').exists())
        self.click('在历史记录查看')
        self.wait_text('已终止', '归档 2 条逐字稿')
        with closing(sqlite3.connect(database)) as db:
            self.assertEqual(db.execute('SELECT status,added FROM youtube_attempts').fetchall(), [('interrupted', 2)])
            self.assertEqual(db.execute('SELECT count(*) FROM youtube_channel_sync').fetchone(), (0,))

    def click_history_task(self, task_id):
        self._wait(f'历史任务 {task_id}', lambda: self._js('''
            const button = document.querySelector('button[data-action="job:' + arguments[0] + '"]');
            if (!button?.getClientRects().length) return false;
            button.click();
            return true;
        ''', task_id))

    def test_unsupported_watch_and_short_link_are_skipped_but_other_failure_can_retry(self):
        self.click_prefix('采集任务')
        self.click('YouTube')

        def submit_link(url):
            self.click('当前任务')
            self.click('＋ 发起采集')
            self.click('粘贴链接')
            self.fill('视频链接', url)
            with self.observe('collect_content') as result:
                self.click('开始采集')
            self.assertTrue(result.ok, result.error)
            return result.data

        for url in ('https://www.youtube.com/watch?v=replay00001', 'https://youtu.be/replay00002'):
            skipped = submit_link(url)
            self.assertEqual(skipped['status'], 'skipped')
            self.wait_text('有跳过', '仅支持普通视频')
            self.click('在历史记录查看')
            self.click_history_task(skipped['taskId'])
            self.wait_text('仅支持普通视频')
            self.assertNotIn('项待补采', self._js('return document.querySelector("dialog[open]").innerText'))
            self.assertIsNone(self._find('补采失败项（1）', 'button'))
            self.click('关闭')
        failed = submit_link('https://youtu.be/broken00001')
        self.assertEqual(failed['status'], 'failed')
        self.wait_text('1 项待补采')
        self.click('在历史记录查看')
        self.click_history_task(failed['taskId'])
        with self.observe('collect_content') as retry:
            self.click('补采失败项（1）')
        self.assertTrue(retry.ok, retry.error)
        self.assertEqual(retry.data['status'], 'success')
        self.assertEqual(retry.data['videoId'], 'broken00001')
        self.wait_text('已归档 1 条逐字稿')
        database, = self.home.glob('.tmp*/library.sqlite')
        with closing(sqlite3.connect(database)) as db:
            self.assertEqual(db.execute('SELECT video_id FROM youtube_videos').fetchall(), [('broken00001',)])
            self.assertEqual(db.execute('SELECT count(*) FROM youtube_channel_sync').fetchone(), (0,))

    def test_sync_metrics_does_not_interrupt_a_running_collection(self):
        from test_youtube_library import seed_library
        seed_library(self.home)
        self._js('location.reload()')
        self._wait('全部视频已载入', lambda: self._js(r'''
            return [...document.querySelectorAll('nav button')]
              .some(button => /全部视频\s+25/.test(button.innerText));
        '''))
        self.click_prefix('采集任务')
        self.click('YouTube')
        self.click('＋ 发起采集')
        self.wait_text('全部（2）')
        self.click('开始采集')
        self._wait('频道开始', (self.home / 'started-boxdemo').exists)
        button = self._wait('YouTube 全部视频', lambda: self._js('''
            const group = [...document.querySelectorAll('aside nav > details')]
                .find(d => d.firstElementChild.textContent.trim() === 'YouTube');
            return group?.querySelector('button') ?? null;
        '''))
        self._call(f"/element/{button['element-6066-11e4-a52e-4f735466cecf']}/click", {})
        self._wait('滚动至最后一排', lambda: self._js('''
            const grid = document.querySelector('.gallery');
            if (!grid?.querySelector('.tile')) return false;
            grid.scrollTop = grid.scrollHeight;
            return !grid.lastElementChild.classList.contains('grid-space');
        '''))
        self.click('阅读逐字稿：归档版本 23')
        self.wait_text('原文末行。')
        with self.observe('sync_youtube_metrics') as sync:
            self.click('同步互动')
        self.assertTrue(sync.ok, sync.error)
        self.click_prefix('采集任务')
        self.wait_text('暂停采集', '终止采集')
        self.assertFalse((self.home / 'started-unbound').exists())
        (self.home / 'finish-boxdemo').touch()
        self._wait('互动同步后开始第二个频道', (self.home / 'started-unbound').exists,
                   timeout=CHANNEL_SWITCH_TIMEOUT)
        (self.home / 'finish-unbound').touch()
        self.wait_text('已归入历史记录')
        database, = self.home.glob('.tmp*/library.sqlite')
        with closing(sqlite3.connect(database)) as db:
            self.assertEqual(db.execute('SELECT kind,status FROM youtube_tasks ORDER BY id').fetchall(),
                             [('channels', 'success'), ('metrics', 'success')])
            self.assertEqual(db.execute('SELECT views FROM youtube_metrics WHERE video_id=? ORDER BY id DESC LIMIT 1',
                                        ('video000023',)).fetchone(), (8123,))

    def test_pause_continue_stop_and_history_filter(self):
        database, = self.home.glob('.tmp*/library.sqlite')
        with closing(sqlite3.connect(database)) as db, db:
            for handle in ('First', 'Second', 'Third'):
                db.execute('''INSERT INTO followed_accounts(platform,handle,handle_key,display_name,
                    profile_url,is_following,collection_enabled) VALUES ('youtube',?,?,?,?,1,0)''',
                    (handle, handle.lower(), handle, f'https://www.youtube.com/@{handle}'))
        self.click_prefix('采集任务')
        self.click('YouTube')
        self.click('＋ 发起采集')
        self.wait_text('全部（3）')
        self.click('开始采集')
        self._wait('首个频道开始', (self.home / 'started-First').exists)
        self.assertIsNone(self._find('查看详情', 'button'))
        with self.observe('control_youtube') as pause:
            self.click('暂停采集')
        self.assertTrue(pause.ok, pause.error)
        self.assertEqual(pause.args['action'], 'pause')
        task_id = pause.args['taskId']
        self.wait_text('正在暂停')
        (self.home / 'finish-First').touch()
        self.wait_text('已暂停', '继续采集', '1 / 3')
        self.assertFalse((self.home / 'started-Second').exists())
        with self.observe('control_youtube') as resume:
            self.click('继续采集')
        self.assertTrue(resume.ok, resume.error)
        self.assertEqual(resume.args, {'taskId': task_id, 'action': 'continue'})
        self._wait('继续第二个频道', (self.home / 'started-Second').exists,
                   timeout=CHANNEL_SWITCH_TIMEOUT)
        with self.observe('control_youtube') as stop:
            self.click('终止采集')
        self.assertTrue(stop.ok, stop.error)
        self.assertEqual(stop.args, {'taskId': task_id, 'action': 'stop'})
        (self.home / 'finish-Second').touch()
        self.wait_text('本轮已终止', '已归入历史记录')
        self.assertFalse((self.home / 'started-Third').exists())
        self.click('在历史记录查看')
        self.wait_text('已终止', '查看详情')
        for status, count in [('已中断', 0), ('已终止', 1)]:
            self._js('''const filter = document.querySelector('select[data-filter=result]');
                filter.value = arguments[0]; filter.dispatchEvent(new Event('change', {bubbles:true}));''', status)
            self.wait_text(f'共 {count} 条')
        self.click('X')
        self.wait_text('暂无历史记录。')
        self.click('YouTube')
        self.assertEqual(self.value('状态'), '已终止')
        self.click('查看详情')
        self.wait_text('手动 · 已终止')
        self.assertEqual(self._js('return document.querySelector("dialog.drawer[open]").getAttribute("aria-labelledby")'), 'modal-title')
        self.click('关闭')
        with closing(sqlite3.connect(database)) as db:
            self.assertEqual(db.execute('SELECT status FROM youtube_tasks WHERE id=?', (task_id,)).fetchone(), ('interrupted',))
            self.assertEqual(db.execute('SELECT count(*) FROM youtube_channel_sync').fetchone()[0], 0)
