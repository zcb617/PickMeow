from contextlib import closing
from datetime import datetime, timedelta, timezone
import json
import sqlite3
import threading

from app import AppTest
from test_resync import _MockCdp, _status


class TestCollect(AppTest):
    use_fxembed_fixture = True

    def follow(self, handle='toolnotes', name='工具笔记', *, go_to_tasks=True):
        self.click_prefix('关注管理')
        self.click('＋ 添加关注')
        self.fill('主页链接', f'https://x.com/{handle}')
        self.wait_text(handle)
        self.fill('昵称', name)
        with self.observe('follow') as followed:
            self.click('保存')
        self.assertTrue(followed.ok, followed.error)
        self.wait_hidden('保存')
        if go_to_tasks:
            self.click_prefix('采集任务')

    def browser(self, *responses):
        cdp = _MockCdp(responses)
        self.addCleanup(cdp.close)
        self.click('采集配置')
        self.choose('Docker浏览器')
        self.fill('Docker浏览器地址', cdp.url)
        with self.observe('save_collection_settings') as saved:
            self.click('保存配置')
        self.assertTrue(saved.ok, saved.error)
        self.wait_text('配置已保存并生效')
        self.click('当前任务')

    def short_only(self):
        self._js('''
            document.querySelector('#collect-authors-panel input[value="Articles"]').click()
            document.querySelector('#collect-authors-panel input[value="post"]').click()
        ''')

    def duration(self, name, value, unit):
        self.fill(name, value)
        self.click(name + '单位')
        self._wait(unit, lambda: self._js('''
            const [label, unit] = arguments;
            const menu = [...document.querySelectorAll('[role="listbox"]')]
                .find(el => el.getAttribute('aria-label') === label);
            const option = [...(menu?.querySelectorAll('[role="option"]') ?? [])]
                .find(el => el.title === unit);
            option?.click();
            return !!option;
        ''', name + '单位', unit))

    def delay_short_post_page(self):
        release = threading.Event()
        self.addCleanup(release.set)

        def delayed_page():
            release.wait(15)
            return {'results': [], 'cursor': None}

        self.fxembed['/2/profile/toolnotes/statuses'] = delayed_page
        return release

    def test_real_link_ipc_archives_short_and_rejects_invalid_timestamp(self):
        self.follow()
        self.fxembed['/2/status/23'] = {'code': 200, 'status': _status('23')}
        self.fxembed['/2/status/24'] = {'code': 200, 'status': _status('24', sec=9_007_199_254_741)}
        for post_id in ('23', '24'):
            if post_id == '24':
                self.click_prefix('采集任务')
            self.click('＋ 发起采集')
            self.click('粘贴链接')
            self.fill('原帖链接', f'https://x.com/toolnotes/status/{post_id}')
            with self.observe('collect_content') as collected:
                self.click('开始采集')
            if post_id == '23':
                self.assertTrue(collected.ok, collected.error)
                self.assertEqual(collected.data['content'], 'post')
                self.wait_text('模拟短文正文', '短文已入库')
            else:
                self.assertFalse(collected.ok)
                self.wait_text('发布时间无效')
        self.click('历史记录')
        with self.observe('short_post_details') as details:
            self.click('查看详情')
        self.assertEqual(len(details.data), 1)
        self.wait_text('手动 · 全部成功', '单篇链接 · 帖子 23')

    def test_scheduled_articles_start_after_dialog_and_do_not_swallow_short_submit(self):
        self.follow()
        self.browser({'error': '模拟专栏需要登录', 'blocked': True})
        self.fxembed['/2/profile/toolnotes/statuses'] = {'results': [], 'cursor': None}
        self.click('＋ 发起采集')
        self.short_only()
        # Make only the isolated application's scheduled article slot due while the dialog is open.
        config, = self.home.glob('.tmp*/browser.json')
        settings = json.loads(config.read_text())
        now = datetime.now()
        settings['schedule'].update(enabled=True, scope=['Articles'],
                                    times=[(now - timedelta(minutes=2)).strftime('%H:%M')],
                                    through=(now - timedelta(minutes=3)).isoformat())
        updated = config.with_suffix('.tmp')
        updated.write_text(json.dumps(settings))
        updated.replace(config)
        self.wait_text('定时 · 全名单采集')
        with self.observe('collect_content') as collected:
            self.click('开始采集')
        self.assertEqual(collected.data, {'mode': 'authors', 'articles': None,
                                          'posts': {'type': 'task', 'status': 'success'}})
        self.wait_text('手动 · 采集短文')
        self.click('终止采集')

    def test_live_manual_short_post_allows_article_and_rejects_only_another_short_post(self):
        self.follow()
        self.browser({'rows': [], 'unverified': 0, 'empty': True, 'loading': False, 'y': 0})
        release = self.delay_short_post_page()
        self.click('＋ 发起采集')
        self.short_only()
        self.click('开始采集')
        self.wait_text('手动 · 采集短文', '正在采集 @toolnotes')

        self.click('＋ 发起采集')
        self.duration('长文采集时间', '2', '小时')
        self._js('''document.querySelector('#collect-authors-panel input[value="post"]').click()''')
        with self.observe('collect_content') as mixed:
            self.click('开始采集')
        self.assertIsNone(mixed.args['request']['author'])
        self.assertEqual(mixed.data['articles'], {'type': 'batch'})
        self.assertEqual(mixed.data['posts'], {'type': 'failed', 'message': '已有短文采集任务正在进行'})
        self.wait_text('短文：已有短文采集任务正在进行', '手动 · 采集短文')
        release.set()

    def test_repeated_short_windows_reset_durations_and_require_content(self):
        self.follow()
        now = int(datetime.now(timezone.utc).timestamp())
        self.fxembed['/2/profile/toolnotes/statuses'] = {
            'results': [_status('23', sec=now - 30), _status('24', sec=now - 30 * 60)],
            'cursor': None,
        }
        for value, unit in [('5', '分钟'), ('1', '小时')]:
            self.click('＋ 发起采集')
            for label in ('长文采集时间', '短文采集时间'):
                self.assertEqual(self.value(label), '1')
                self.assertEqual(self._js('return arguments[0].title', self._find(label + '单位', 'button')), '小时')
            self.short_only()
            self.fill('长文采集时间', '0')  # An unselected kind must not block submission.
            self.fill('短文采集时间', '1.5')
            self.assertIsNone(self._find('开始采集', 'button', True))
            self.duration('短文采集时间', value, unit)
            with self.observe('collect_content') as finished:
                self.click('开始采集')
            self.assertEqual(finished.data['posts']['status'], 'success')
            self.assertIsNone(finished.args['request']['articleMinutes'])
        self.click('＋ 发起采集')
        self._js('''document.querySelector('#collect-authors-panel input[value="Articles"]').click()''')
        self.assertIsNone(self._find('开始采集', 'button', True))
        self.click('取消')
        with self.observe('short_post_history') as history:
            self.click('历史记录')
        self.assertEqual([(row['to'] - row['from'], row['added']) for row in history.data],
                         [(60 * 60_000, 1), (5 * 60_000, 1)])

    def test_covered_scheduled_window_shows_checkpoint_instead_of_reversed_range(self):
        self.follow()
        database, = self.home.glob('.tmp*/library.sqlite')
        # Seed completed history without enabling a scheduler that would use the live adapter.
        with closing(sqlite3.connect(database.as_uri() + '?mode=rw', uri=True)) as db, db:
            task = db.execute('''INSERT INTO short_post_tasks
                (from_ms,to_ms,started_ms,ended_ms,status,trigger)
                VALUES (1000,2000,3000,4000,'success','scheduled')''').lastrowid
            db.execute('''INSERT INTO short_post_task_authors
                (task_id,account_id,handle,from_ms,status)
                SELECT ?,id,handle,2500,'success' FROM followed_accounts WHERE handle='toolnotes' ''',
                       (task,))
        self.click('历史记录')
        self.wait_text('定时', '作者成功 1/1 位')
        with self.observe('short_post_details') as details:
            self.click('查看详情')
        author, = details.data
        self.assertIsNone(author['from'])
        self.assertEqual(author['coveredThrough'], 2500)
        self.wait_text('定时 · 全部成功', '已覆盖至', '无需采集')

    def test_single_author_long_completion_time_excludes_waiting_for_short_post(self):
        self.follow()
        self.browser({'rows': [], 'unverified': 0, 'empty': True, 'loading': False, 'y': 0})
        release = self.delay_short_post_page()
        self.click_prefix('关注管理')
        self.click('采集')
        self.wait_text('已选 1 位')
        self.duration('长文采集时间', '2', '小时')
        self.duration('短文采集时间', '3', '分钟')
        self._js('''document.querySelector('#collect-authors-panel input[value="post"]').click()''')
        with self.observe('collect_content') as mixed:
            self.click('开始采集')
            self.wait_text('正在采集 @toolnotes')
            finished = self._wait('长文结束事件', lambda: self._js('''
                return window.e2eObservation.events?.find(event => event.type === 'authorFinished') || null
            '''))
            self.assertFalse(self._js('return !!window.e2eObservation.response'))
            released = self._js('return Date.now()')
            release.set()
        self.assertEqual(mixed.args['request']['author'], 'toolnotes')
        self.assertEqual(mixed.data['articles']['type'], 'author')
        self.assertEqual(mixed.data['articles']['ended'], finished['ended'])
        report = mixed.data['articles']['report']
        self.assertEqual(report['to'] - report['from'], 2 * 60 * 60_000)
        self.assertLessEqual(finished['ended'], released)
        self.assertEqual(mixed.data['posts'], {'type': 'task', 'status': 'success'})

    def test_collect_modal_keeps_height_and_collects_only_checked_authors(self):
        self.follow(go_to_tasks=False)
        self.follow('second', '第二位', go_to_tasks=False)
        self.follow('excluded', '不采集')
        empty = {'rows': [], 'unverified': 0, 'empty': True, 'loading': False, 'y': 0}
        self.browser(empty, empty)
        fetched = []

        def timeline(handle):
            fetched.append(handle)
            return {'results': [], 'cursor': None}

        for handle in ('toolnotes', 'second', 'excluded'):
            self.fxembed[f'/2/profile/{handle}/statuses'] = lambda h=handle: timeline(h)

        self.click('＋ 发起采集')
        self.wait_text('共 3 位已启用')

        def height():
            return self._js('return document.querySelector(".collect-dialog").getBoundingClientRect().height')

        self.click('平台')
        self._wait('X、YouTube 和 B 站平台选项', lambda: self._js('''
            const options = [...document.querySelectorAll('[role="listbox"][aria-label="平台"] [role="option"]')];
            return options.map(el => el.querySelector('.text').innerText).join('|') === 'X|YouTube|B 站' &&
                   options[0].getAttribute('aria-selected') === 'true';
        '''))
        self.screenshot('platform')
        self.click('平台')
        expanded = height()
        self.duration('长文采集时间', '4', '小时')
        self.duration('短文采集时间', '2', '天')
        self.choose('手动指定')
        self.wait_text('已选 0 位')
        self.assertIsNone(self._find('开始采集', 'button', True))
        self.assertEqual(height(), expanded)
        self._js('''document.querySelector('#collect-authors-panel input[value="post"]').click()''')

        search = '搜索关注名单中的作者'

        def toggle(handle):
            # Click the row text, not the checkbox itself.
            self._js('''
                const row = [...document.querySelectorAll('.author-item')]
                    .find(item => item.querySelector('input').value === arguments[0]);
                row.querySelector('.author-name').click();
            ''', handle)

        self.fill(search, 'toolnotes')
        toggle('toolnotes')
        self.wait_text('已选 1 位')
        toggle('toolnotes')
        self.wait_text('已选 0 位')
        self.assertIsNone(self._find('开始采集', 'button', True))
        toggle('toolnotes')
        self.fill(search, 'second')
        toggle('second')
        self.wait_text('已选 2 位')
        self.fill(search, 'no-match')
        self.wait_text('没有匹配的作者', '已选 2 位')
        self.assertEqual(height(), expanded)
        self.choose('全部已启用')
        self.wait_text('共 3 位已启用')
        self.assertEqual(height(), expanded)
        self.click('粘贴链接')
        self.assertEqual(height(), expanded)
        self.click('按作者采集')
        self.choose('手动指定')
        self.wait_text('已选 2 位', '没有匹配的作者')
        self.assertEqual(self.value(search), 'no-match')
        self.assertEqual(height(), expanded)
        self.fill(search, '')
        self.assertTrue(self._js('''
            const body = document.querySelector('.collect-dialog .body');
            return body.scrollHeight === body.clientHeight;
        '''))
        self.screenshot('specified')

        self.resize_window(900, 540)
        self._wait('弹窗缩至窗口高度', lambda: height() < expanded)
        small = height()
        self.assertTrue(self._js('''
            const body = document.querySelector('.collect-dialog .body');
            const footer = document.querySelector('.collect-dialog .foot');
            const before = footer.getBoundingClientRect().bottom;
            body.scrollTop = body.scrollHeight;
            const scrolled = body.scrollTop > 0 && before <= innerHeight &&
                             before === footer.getBoundingClientRect().bottom;
            body.scrollTop = 0;
            return scrolled;
        '''))
        self.click('粘贴链接')
        self.assertEqual(height(), small)
        self.click('按作者采集')
        self.assertEqual(height(), small)
        self.screenshot('small')

        with self.observe('collect_content') as mixed:
            self.click('开始采集')
        self.assertEqual(mixed.args['request']['author'], ['toolnotes', 'second'])
        self.assertEqual(mixed.data, {'mode': 'authors', 'articles': {'type': 'batch'},
                                     'posts': {'type': 'task', 'status': 'success'}})
        self.assertCountEqual(fetched, ['toolnotes', 'second'])
        self.wait_text('手动 · 指定作者（2 位作者）', '已归入历史记录')
        self.assertNotIn('全名单采集', self.page_text())
        with self.observe('short_post_history') as posts:
            self.click('历史记录')
        short, = posts.data
        self.assertEqual(short['total'], 2)
        self.assertEqual(short['success'], 2)
        self.assertEqual(short['to'] - short['from'], 2 * 24 * 60 * 60_000)
        with self.observe('batch_history') as articles:
            self.click('刷新')
        long, = articles.data['records']
        self.assertTrue(long['specified'])
        self.assertEqual(long['handles'], ['toolnotes', 'second'])
        self.assertEqual(long['outcomes'], {'toolnotes': 'complete', 'second': 'complete'})
