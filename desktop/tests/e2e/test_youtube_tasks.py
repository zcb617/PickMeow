from contextlib import closing
from datetime import datetime
import json
import sqlite3

from app import AppTest


class TestYoutubeTasks(AppTest):
    def setUp(self):
        super().setUp()
        cli = self.home / 'ytd'
        cli.write_text("""#!/bin/sh
[ "$*" = 'channel https://www.youtube.com/@FixtureChannel --json' ] || exit 1
echo channel >> "$HOME/calls"
[ ! -e "$HOME/offline" ] || exit 1
echo '{"ok":true,"data":{"channelId":"UC0000000000000000000000","channelName":"示例","avatarUrl":null}}'
""")
        cli.chmod(0o700)

    def test_channel_profile_only_on_add_and_refresh(self):
        account = self.follow_channel()
        calls = self.home / 'calls'
        self.assertEqual(calls.read_text().splitlines(), ['channel'])
        with self.observe('refresh_youtube_profile') as refreshed:
            self.click('刷新')
        self.assertTrue(refreshed.ok, refreshed.error)
        self.assertEqual(refreshed.args, {'id': account})
        self.wait_text('已刷新频道资料', '测试频道', '已暂停')
        self.assertEqual(calls.read_text().splitlines(), ['channel', 'channel'])
        with closing(self.database()) as db:
            self.assertEqual(db.execute('SELECT name FROM youtube_channel_profiles').fetchall(), [('示例',)])
            self.assertEqual(db.execute('SELECT count(*) FROM youtube_tasks').fetchone(), (0,))

    def test_failed_channel_refresh_keeps_profile_and_can_retry(self):
        self.follow_channel()
        with closing(self.database()) as db, db:
            db.execute("UPDATE youtube_channel_profiles SET avatar_data_url='data:image/png;base64,AA=='")
        offline = self.home / 'offline'
        offline.touch()
        with self.observe('refresh_youtube_profile') as failed:
            self.click('刷新')
        self.assertFalse(failed.ok)
        self.wait_text('频道资料获取失败', '测试频道')
        with closing(self.database()) as db:
            self.assertEqual(db.execute('SELECT name,avatar_data_url FROM youtube_channel_profiles').fetchone(),
                             ('示例', 'data:image/png;base64,AA=='))
        offline.unlink()
        self.click('刷新')
        self.wait_text('已刷新频道资料')
        self.assertNotIn('频道资料获取失败', self.page_text())

    def follow_channel(self):
        self.click_prefix('关注管理')
        self.click('＋ 添加关注')
        self.fill('主页链接', 'https://www.youtube.com/@FixtureChannel')
        self.wait_text('YouTube · @FixtureChannel')
        self.fill('昵称', '测试频道')
        checkbox = self._find('参与 YouTube 定时采集', 'input[type=checkbox]')
        self.assertIsNotNone(checkbox)
        self.assertFalse(self._js('return arguments[0].checked', checkbox))
        with self.observe('follow') as followed:
            self.click('保存')
        self.assertTrue(followed.ok, followed.error)
        self.assertFalse(followed.args['youtubeEnabled'])
        self.wait_text('测试频道', '定时采集', '已暂停')
        return followed.data

    def database(self):
        database, = self.home.glob('.tmp*/library.sqlite')
        return sqlite3.connect(database.as_uri() + '?mode=rw', uri=True)

    def archive_fixture(self, db, video_id):
        db.execute('''INSERT INTO youtube_videos
            (video_id,channel_id,channel_name,title,published_date,source_url,transcript,segments)
            VALUES (?, 'UC0000000000000000000000', '测试频道', '录制样本', '2026-12-28', ?, '测试逐字稿', '[]')''',
                   (video_id, f'https://www.youtube.com/watch?v={video_id}'))

    def test_follow_status_dropdown(self):
        self.follow_channel()
        for label, expected in [('已启用', '没有匹配的关注账号'), ('已暂停', '测试频道'), ('全部状态', '测试频道')]:
            self.click('采集状态')
            option = self._wait(label, lambda: self._find(label, '.follows .menu.right [role=option] .text'))
            self._call(f"/element/{option['element-6066-11e4-a52e-4f735466cecf']}/click", {})
            self.wait_text(expected)
            self.assertEqual(self._js('return document.querySelector(".follows [role=combobox]").title'), label)

    def test_follow_preview_checkbox_and_only_youtube_duplicate_prompt(self):
        self.resize_window(1040, 700)
        self.click_prefix('关注管理')
        self.click('YouTube 0')
        self.click('＋ 添加关注')
        checkbox = '参与 YouTube 定时采集'
        self.assertIsNone(self._find(checkbox, 'input[type=checkbox]'))
        self.fill('主页链接', 'https://example.invalid/@FixtureChannel')
        self.wait_text('目前仅支持 X 和 YouTube 账号主页')
        self.assertIsNone(self._find(checkbox, 'input[type=checkbox]'))
        self.fill('主页链接', 'https://www.youtube.com/@FixtureChannel')
        self.wait_text('YouTube · @FixtureChannel')
        toggle = self._find(checkbox, 'input[type=checkbox]')
        self.assertFalse(self._js('return arguments[0].checked', toggle))
        self._js('arguments[0].click()', toggle)
        self.assertTrue(self._js('return arguments[0].checked', toggle))
        self.fill('主页链接', 'https://x.com/FixtureChannel')
        self.wait_text('X · @FixtureChannel')
        self.assertIsNone(self._find(checkbox, 'input[type=checkbox]'))
        with self.observe('follow') as x_follow:
            self.click('保存')
        self.assertTrue(x_follow.ok, x_follow.error)
        self.assertIsNone(x_follow.args['youtubeEnabled'])
        self.assertFalse((self.home / 'calls').exists())
        self.assertIsNone(self._find('刷新', '.follows .buttons button'))

        self.click('YouTube 0')
        self.click('＋ 添加关注')
        self.fill('主页链接', 'https://www.youtube.com/@Other')
        self.wait_text('YouTube · @Other')
        self._js('arguments[0].click()', self._find(checkbox, 'input[type=checkbox]'))
        self.fill('主页链接', 'https://www.youtube.com/@FixtureChannel')
        self.wait_text('YouTube · @FixtureChannel')
        self.assertFalse(self._js('return arguments[0].checked', self._find(checkbox, 'input[type=checkbox]')))
        self.fill('昵称', '原频道昵称')
        self.fill('备注', '原备注')
        with self.observe('follow') as yt_follow:
            self.click('保存')
        self.assertTrue(yt_follow.ok, yt_follow.error)
        self.assertFalse(yt_follow.args['youtubeEnabled'])
        self.wait_text('原频道昵称', '已暂停')

        self.click('＋ 添加关注')
        self.fill('主页链接', 'https://m.youtube.com/@fixturechannel')
        self.wait_text('YouTube · @fixturechannel')
        self.fill('昵称', '.')
        with self.observe('follow') as invalid:
            self.click('保存')
        self.assertFalse(invalid.ok)
        self.assertEqual(self.alert().strip(), '昵称须为 1–80 个字符，且不能仅包含点或空格')
        self.fill('昵称', '不应覆盖')
        with self.observe('follow') as duplicate:
            self.click('保存')
        self.assertFalse(duplicate.ok)
        self.assertEqual(self.alert().strip(), '已关注该频道，请直接编辑。')
        self.assertEqual(self.value('昵称'), '不应覆盖')
        self.screenshot('youtube-duplicate-follow')
        self.fill('主页链接', 'https://x.com/fixturechannel')
        self.wait_text('X · @fixturechannel')
        with self.observe('follow') as x_duplicate:
            self.click('保存')
        self.assertFalse(x_duplicate.ok)
        self.assertEqual(self.alert().strip(), '已关注该平台账号，请直接编辑')
        self.click('取消')
        with closing(self.database()) as db:
            self.assertEqual(db.execute('''SELECT platform,display_name,notes,collection_enabled
                FROM followed_accounts ORDER BY platform''').fetchall(),
                [('x', 'FixtureChannel', '', 1), ('youtube', '原频道昵称', '原备注', 0)])

    def test_paused_follow_preselects_internal_id_and_submits_positive_calendar_days(self):
        account_id = self.follow_channel()
        self.click('启用 测试频道 的定时采集')
        self.wait_text('频道已启用，YouTube 总开关仍关闭')
        self.click('暂停 测试频道 的定时采集')
        self.wait_text('仅暂停定时采集，仍可手动采集')
        self.assertIsNotNone(self._find('视频', 'button', True))
        self.click('采集')
        self.wait_text('已选 1 个频道', '定时已暂停', '从现在向前回溯。包括已暂停定时采集的频道，不改变定时进度。')
        self.assertEqual(self.value('视频采集时间'), '1')
        self.assertEqual(self._js("return [...document.querySelectorAll('#unit option')].map(o=>o.text)"), ['天'])
        self.fill('搜索频道', '不会匹配')
        self.wait_text('没有匹配的频道', '已选 1 个频道')
        for invalid in ('', '0', '-1', '1.5', '4294967296'):
            self.fill('视频采集时间', invalid)
            self.assertIsNone(self._find('开始采集', 'button', True))
        self.fill('视频采集时间', '2')
        # Invalidate the account after selection in the test database. The Service must reject
        # the stale internal ID before any adapter call and must not expand the selection to all.
        with closing(self.database()) as db, db:
            db.execute('UPDATE followed_accounts SET is_following=0 WHERE id=?', (account_id,))
        with self.observe('collect_content') as collected:
            self.click('开始采集')
        self.assertFalse(collected.ok)
        self.assertEqual(collected.args['request'], {
            'mode': 'youtubeChannels', 'accountIds': [account_id], 'days': 2,
        })
        self.wait_text(collected.error)
        with closing(self.database()) as db:
            self.assertEqual(db.execute('SELECT count(*) FROM youtube_tasks').fetchone()[0], 0)

    def test_switching_back_to_x_preserves_its_duration_controls(self):
        self.click_prefix('采集任务')
        self.click('＋ 发起采集')
        self.fill('长文采集时间', '7')

        def x_layout():
            return self._js('''return [...document.querySelectorAll('dialog[open] .head, dialog[open] button, dialog[open] input')]
                .filter(el => el.checkVisibility()).map(el => {
                    const {x, y, width, height} = el.getBoundingClientRect();
                    return [x, y, width, height];
                })''')

        direct = x_layout()

        def select_platform(name):
            self.click('平台')
            self._wait(name, lambda: self._js('''
                const option = [...document.querySelectorAll('[role=listbox][aria-label="平台"] [role=option]')]
                    .find(el => el.title === arguments[0]);
                option?.click();
                return !!option;
            ''', name))

        select_platform('YouTube')
        self.assertEqual(self.value('视频采集时间'), '1')
        self.assertIsNone(self._find('长文采集时间单位', 'button'))
        self._js('''
            const select = document.querySelector('#manual-source');
            select.value = 'x';
            select.dispatchEvent(new Event('change', { bubbles: true }));
        ''')
        self.assertEqual(self.value('长文采集时间'), '7')
        self.assertEqual(x_layout(), direct)
        units = self._find('长文采集时间单位', 'button')
        self.assertIsNotNone(units)
        self.assertEqual(self._js('return arguments[0].title', units), '小时')
        self.assertIsNone(self._find('视频采集时间', 'input'))

    def test_youtube_explicit_unsupported_links_keep_form_and_allow_retry(self):
        self.resize_window(1040, 700)
        video_id = 'fixture0001'
        with closing(self.database()) as db, db:
            self.archive_fixture(db, video_id)
        self.click_prefix('采集任务')
        self.click('YouTube')
        self.click('＋ 发起采集')
        self.click('粘贴链接')
        hint = '仅支持普通视频，不支持短视频、直播或播放列表。'
        self._js("window.e2eObservation = {command: 'collect_content', count: 0}")
        try:
            for url in (
                f'https://www.youtube.com/shorts/{video_id}',
                f'https://m.youtube.com/live/{video_id}',
                'https://www.youtube.com/playlist?list=PLfixture',
            ):
                with self.subTest(url=url):
                    self.fill('视频链接', url)
                    self.assertNotIn(hint, self.page_text())
                    self.click('开始采集')
                    self.assertEqual(self.alert().strip(), hint)
                    self.assertEqual(self.value('视频链接'), url)
                    self.assertEqual(self._js("return document.querySelector('dialog[open] .error').innerText"), hint)
            self.assertEqual(self._js('return window.e2eObservation.count'), 0)
            self.screenshot('unsupported-playlist')
        finally:
            self._js('delete window.e2eObservation')
        with closing(self.database()) as db:
            self.assertEqual(db.execute('SELECT count(*) FROM youtube_tasks').fetchone(), (0,))
        link = f'https://www.youtube.com/watch?v={video_id}&list=PLfixture'
        self.fill('视频链接', link)
        with self.observe('collect_content') as accepted:
            self.click('开始采集')
        self.assertTrue(accepted.ok, accepted.error)
        self.assertEqual(accepted.args['request'], {'mode': 'link', 'url': link})
        self.assertTrue(accepted.data['existing'])
        self.assertFalse(self._js('return !!document.querySelector("dialog[open]")'))
        self.wait_text('本轮已完成', '已归档，未重复转写')

    def test_x_entry_still_forwards_youtube_shorts_to_backend(self):
        self.click_prefix('采集任务')
        self.click('＋ 发起采集')
        self.click('粘贴链接')
        url = 'https://www.youtube.com/shorts/fixture0001'
        self.fill('原帖链接', url)
        with self.observe('collect_content') as collected:
            self.click('开始采集')
        self.assertFalse(collected.ok)
        self.assertEqual(collected.args['request'], {'mode': 'link', 'url': url})
        self.wait_text('不支持', '当前任务')
        self.assertTrue(self._js('''
            return document.querySelector('.sources button[aria-pressed=true]').textContent.trim() === 'YouTube'
        '''))

    def test_invalid_link_uses_youtube_prompt_but_valid_x_link_still_routes_to_x(self):
        self.click_prefix('采集任务')
        self.click('YouTube')
        for invalid in (
            'https://example.invalid/watch?v=video000001',
            'https://example.invalid:8443/watch?v=video000001',
        ):
            with self.subTest(url=invalid):
                self.click('＋ 发起采集')
                self.click('粘贴链接')
                self.fill('视频链接', invalid)
                with self.observe('collect_content') as rejected:
                    self.click('开始采集')
                self.assertFalse(rejected.ok)
                self.assertEqual(rejected.args['request'], {'mode': 'link', 'url': invalid})
                self.assertEqual(self.alert().strip(), '请输入有效的 YouTube 视频链接。')
                self.assertFalse(self._js('return !!document.querySelector("dialog[open]")'))

        self.click('＋ 发起采集')
        self.click('粘贴链接')
        x_link = 'https://x.com/NotFollowed/status/123456789'
        self.fill('视频链接', x_link)
        with self.observe('collect_content') as x_result:
            self.click('开始采集')
        self.assertFalse(x_result.ok)
        self.assertEqual(x_result.args['request'], {'mode': 'link', 'url': x_link})
        self.wait_text('作者不在 X 关注名单中')
        self.assertEqual(self._js('return document.querySelector(".sources button[aria-pressed=true]").textContent.trim()'), 'X')

    def test_existing_video_shows_existing_notice_and_opens_local_transcript(self):
        video_id = 'fixture0001'
        with closing(self.database()) as db, db:
            self.archive_fixture(db, video_id)
        self.click_prefix('采集任务')
        self.click('YouTube')
        self.click('＋ 发起采集')
        self.click('粘贴链接')
        self.fill('视频链接', f'https://youtu.be/{video_id}')
        with self.observe('collect_content') as collected:
            self.click('开始采集')
        self.assertTrue(collected.ok, collected.error)
        self.assertEqual(collected.data['videoId'], video_id)
        self.assertTrue(collected.data['existing'])
        self.wait_text('本轮已完成', '已归档，未重复转写')
        self.click('查看素材')
        self.wait_text('测试逐字稿', '视频已归档，未重复转写', '2026-12-28 发布')

    def test_history_material_action_distinguishes_single_videos_from_channel_batches(self):
        self.resize_window(1040, 700)
        account_id = self.follow_channel()
        with closing(self.database()) as db, db:
            link_video, metrics_video = 'fixture0001', 'fixture0002'
            self.archive_fixture(db, link_video)
            self.archive_fixture(db, metrics_video)

            def task(kind, status, started):
                return db.execute('''INSERT INTO youtube_tasks(kind,trigger,started_ms,ended_ms,status)
                    VALUES (?,'manual',?,?,?)''', (kind, started, started + 1, status)).lastrowid

            link = task('link', 'success', 100)
            metrics = task('metrics', 'success', 200)
            batch = task('channels', 'success', 300)
            pending = task('channels', 'partial', 400)
            db.executemany('''INSERT INTO youtube_attempts
                (task_id,sequence,stage,video_id,target_name,automatic_retry,status)
                VALUES (?,?,?,?,'录制样本',0,'success')''', [
                (link, 1, 'transcript', link_video), (metrics, 1, 'metrics', metrics_video),
                (batch, 2, 'metrics', metrics_video), (pending, 2, 'metrics', metrics_video),
                (pending, 3, 'transcript', link_video),
            ])
            db.executemany('''INSERT INTO youtube_attempts
                (task_id,sequence,stage,account_id,target_name,from_date,to_date,automatic_retry,status)
                VALUES (?,1,'channel',?,'测试频道','2026-12-28','2026-12-28',0,?)''',
                [(batch, account_id, 'success'), (pending, account_id, 'partial')])

        def history():
            self.click_prefix('采集任务')
            self.click('YouTube')
            self.click('历史记录')

        def detail(task_id, expected_actions):
            with self.observe('youtube_details') as result:
                self._wait(f'任务 #{task_id}', lambda: self._js('''
                    const row = document.querySelector('tr[data-action="job:' + arguments[0] + '"]');
                    if (!row?.getClientRects().length) return false;
                    row.querySelector('button').click();
                    return true;
                ''', task_id))
            self.assertTrue(result.ok, result.error)
            self.assertEqual(result.data['task']['id'], task_id)
            self._wait('任务详情已载入', lambda: '正在读取频道和视频明细…' not in self.page_text())
            self.assertEqual(self._js('''return [...document.querySelectorAll('dialog[open] .detail-log button')]
                .map(button => [button.dataset.action, button.innerText.trim()]);'''), expected_actions)

        history()
        detail(batch, [])
        self.wait_text('已更新 1 条互动记录。')
        self.screenshot('batch-metrics-no-material')
        self.click('关闭')
        detail(pending, [[f'retry:{pending}', '重试本轮待处理频道（1）']])
        self.screenshot('batch-retry-only')
        self.click('关闭')
        for task_id, video, screenshot in [(link, link_video, 'single-link'), (metrics, metrics_video, 'single-metrics')]:
            detail(task_id, [[f'openVideo:{video}', '查看素材']])
            self.screenshot(screenshot)
            with self.observe('get_youtube_video') as opened:
                self.click('查看素材')
            self.assertTrue(opened.ok, opened.error)
            self.assertEqual(opened.args['id'], video)
            self.wait_text('测试逐字稿')
            history()

    def test_configuration_scrolls_to_platform_and_saves_independent_times(self):
        self.click_prefix('采集任务')
        self.click('采集配置')

        def at_section(section):
            return self._wait(section, lambda: self._js('''
                const heading = document.getElementById(arguments[0]);
                if (!heading) return false;
                const section = heading.closest('section');
                const scroll = section.closest('.scroll');
                return Math.abs(section.getBoundingClientRect().top - scroll.getBoundingClientRect().top) < 2;
            ''', section))

        def daily_time(add_button, section, time, *, duplicate=False):
            self.click(add_button)
            hour, minute = time.split(':')
            for label, value in [('小时', hour), ('分钟', minute)]:
                self.click(label)
                self._wait(value, lambda: self._js('''
                    const option = [...document.querySelectorAll('[role=listbox] [role=option]')]
                        .find(el => el.innerText.trim() === arguments[0]);
                    option?.click();
                    return !!option;
                ''', value))
            self.click('确定')
            if duplicate:
                self.wait_text(f'{time} 已在时间表里')
                self.click('取消编辑')
            else:
                self.wait_text(time, section)

        at_section('x-heading')
        daily_time('＋ 添加时间', '长文采集', '12:00')
        self.click('YouTube')
        at_section('youtube-heading')
        self.wait_text('首次回溯 90 天', '之后从各自上次成功的位置继续')
        daily_time('添加普通视频时间', '普通视频采集', '13:15')
        daily_time('添加普通视频时间', '普通视频采集', '13:15', duplicate=True)
        self.click('X')
        at_section('x-heading')
        youtube_plan = {'enabled': False, 'times': ['13:15'], 'poToken': False, 'useGpu': False}
        with self.observe('save_collection_settings') as saved:
            self.click('保存配置')
        self.assertTrue(saved.ok, saved.error)
        self.assertEqual(saved.args['plan']['times'], ['12:00'])
        self.assertEqual(saved.args['plan']['youtube'], youtube_plan)
        self.wait_text('配置已保存并生效')
        self.click('当前任务')
        with self.observe('collection_settings') as loaded:
            self.click('采集配置')
        self.assertTrue(loaded.ok, loaded.error)
        self.assertEqual(loaded.data['plan']['times'], ['12:00'])
        self.assertEqual(loaded.data['plan']['youtube'], youtube_plan)
        self.click('YouTube')
        at_section('youtube-heading')
        self.click('删除普通视频时间 13:15')
        self.assertIsNone(self._find('修改普通视频时间 13:15', 'button'))
        self.click('放弃修改')
        self.wait_text('修改后统一保存')
        self.assertIsNotNone(self._find('修改普通视频时间 13:15', 'button'))

    def test_unfollowed_history_retry_is_skipped_and_keeps_pending_progress(self):
        channel_id = self.follow_channel()
        with closing(self.database()) as db, db:
            original = db.execute('''INSERT INTO youtube_tasks (kind,trigger,started_ms,ended_ms,status)
                VALUES ('channels','manual',100,200,'failed')''').lastrowid
            db.execute('''INSERT INTO youtube_attempts
                (task_id,sequence,stage,account_id,target_name,from_date,to_date,automatic_retry,status)
                VALUES (?,1,'channel',?,'测试频道','2026-12-26','2026-12-27',0,'failed')''', (original, channel_id))
            db.execute('''INSERT INTO youtube_channel_sync
                (account_id,initial_from_date,through_date,last_attempt_ms)
                VALUES (?,'2026-12-01','2026-12-26',90)''', (channel_id,))
            db.execute('UPDATE followed_accounts SET is_following=0 WHERE id=?', (channel_id,))
        self.click_prefix('采集任务')
        self.click('YouTube')
        self.click('历史记录')
        self.wait_text('1 项待补采')
        self.click('查看详情')
        with self.observe('collect_content') as retry:
            self.click('重试本轮待处理频道（1）')
        self.assertTrue(retry.ok, retry.error)
        self.assertEqual(retry.data['status'], 'skipped')
        self.wait_text('有跳过', '已归入历史记录')
        self.assertNotIn('检查完成，没有新视频', self._js('return document.body.innerText'))
        self.click('在历史记录查看')
        self._js('''const filter = document.querySelector('select[data-filter=result]');
            filter.value = '有跳过'; filter.dispatchEvent(new Event('change', {bubbles:true}));''')
        self.wait_text('共 1 条')
        with self.observe('youtube_details') as skipped:
            self.click('查看详情')
        self.assertTrue(skipped.ok, skipped.error)
        self.assertEqual(skipped.data['task']['status'], 'skipped')
        self.assertEqual(skipped.data['task']['sourceTaskId'], original)
        self.assertEqual(skipped.data['task']['unresolved'], 0)
        self.assertEqual(skipped.data['attempts'][0]['result']['status'], 'skipped')
        self.wait_text('该频道已取消关注')
        self.assertIsNone(self._find('重试本轮待处理频道（1）', 'button'))
        with closing(self.database()) as db:
            self.assertEqual(db.execute('SELECT through_date,last_attempt_ms FROM youtube_channel_sync WHERE account_id=?',
                                        (channel_id,)).fetchone(), ('2026-12-26', 90))
            self.assertEqual(db.execute('SELECT status FROM youtube_tasks WHERE id=?', (original,)).fetchone(), ('failed',))

    def test_history_keeps_original_failure_and_links_successful_retry(self):
        channel_id = self.follow_channel()
        video_id = 'fixture0001'
        from_date, to_date = '2026-12-28', '2026-12-29'
        started_ms = int(datetime(2026, 12, 29, 14, 30, 45).timestamp() * 1000)
        with closing(self.database()) as db, db:
            self.archive_fixture(db, video_id)
            first = db.execute('''INSERT INTO youtube_tasks (kind,trigger,started_ms,ended_ms,status)
                VALUES ('channels','manual',?,?,'partial')''', (started_ms, started_ms + 1000)).lastrowid
            retry = db.execute('''INSERT INTO youtube_tasks
                (kind,trigger,source_task_id,started_ms,ended_ms,status)
                VALUES ('channels','retry',?,?,?,'success')''',
                               (first, started_ms + 2000, started_ms + 3000)).lastrowid
            db.executemany('''INSERT INTO youtube_attempts
                (task_id,sequence,stage,account_id,target_name,from_date,to_date,automatic_retry,status,added,complete_scan,failures)
                VALUES (?,1,'channel',?,'测试频道',?,?,0,?,?,1,?)''', [
                (first, channel_id, from_date, to_date, 'partial', 0,
                 json.dumps([{'video_id': video_id, 'reason': '逐字稿请求超时'}])),
                (retry, channel_id, from_date, to_date, 'success', 1, '[]'),
            ])
            db.execute('''INSERT INTO youtube_channel_sync
                (account_id,initial_from_date,through_date,last_attempt_ms) VALUES (?,?,?,?)''',
                (channel_id, from_date, to_date, started_ms + 2000))
        self.click_prefix('采集任务')
        self.click('历史记录')
        self.click('YouTube')
        self.wait_text('部分失败', '已解决', f'补采自 #{first}')
        with self.observe('youtube_details') as details:
            self._js('''
                const rows = [...document.querySelectorAll('.history tr')];
                rows.find(row => row.getClientRects().length && row.innerText.includes('部分失败'))
                    .querySelector('button').click();
            ''')
        self.assertTrue(details.ok, details.error)
        self.assertEqual(details.data['task']['id'], first)
        self.assertEqual(details.data['task']['status'], 'partial')
        self.assertTrue(details.data['task']['resolved'])
        self.assertEqual(details.data['attempts'][0]['target']['window'], {
            'fromDate': from_date, 'toDate': to_date,
        })
        self.wait_text('逐字稿请求超时', '已解决 · 原任务结果保留', '14:30:45')
        self.assertEqual(self._js(r'''
            return document.querySelector('.detail-log [data-history-window]')
                .innerText.trim().replace(/\s+/g, ' ');
        '''), '2026/12/28 至 2026/12/29')
        self.click('关闭')
        self.click('X')
        self.wait_text('暂无历史记录。')
        self.click('YouTube')
        self.wait_text('部分失败', f'补采自 #{first}')
