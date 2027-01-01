"""B 站定稿验收：真实 WebKit / IPC / Rust / 独立临时 SQLite，外部 ytd 使用隔离替身。"""
import base64
from contextlib import closing
from datetime import datetime
import json
import sqlite3
import struct
import zlib

from app import AppTest, DESKTOP
from test_youtube_library import seed_library as seed_youtube

SINGLE = 'BV1vAU6zVEb2'
MULTI = 'BV1Jx411k7ez'
PARTIAL = 'BV1Km92zPEq7'
UID = '28471920'
NAME = '林间系统笔记'
OBSERVED = int(datetime(2027, 1, 1, 9, 0, 22).timestamp() * 1000)
TITLES = {
    SINGLE: 'Opus 5.6 与 Gemini Helium 挑战第一代屎山代码重构实测',
    MULTI: '【全12集】Linux 桌面环境与 systemd 运维从入门到排错实战教程',
    PARTIAL: 'SQLite 本地应用架构与迁移演进（共6讲）',
}
PART_TITLES = ['课程导览与实验环境准备', '目录结构、权限模型与常用排查命令',
               'systemd 单元文件与日志 journalctl 实战', '网络命名空间与本地代理排查',
               '磁盘挂载、UUID 与启动故障修复', 'SSH 密钥管理与端口转发技巧',
               'Docker 容器网络与数据卷隔离', 'Linux 图形界面登录流程与显示管理器',
               '进程资源限制与 cgroups 基础', '定时任务 timer 替代 cron 实践',
               '备份脚本与增量校验清单', '完整排错演练与总结']
DURATIONS = [258, 582, 665, 510, 612, 475, 740, 174, 555, 400, 488, 790]


def png(width, height):
    def chunk(kind, data):
        return struct.pack('!I', len(data)) + kind + data + struct.pack('!I', zlib.crc32(kind + data))
    rows = b''.join(b'\0' + bytes([30 + y * 45 // height, 58 + y * 40 // height, 95]) * width
                    for y in range(height))
    return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('!2I5B', width, height, 8, 2, 0, 0, 0))
            + chunk(b'IDAT', zlib.compress(rows)) + chunk(b'IEND', b''))


CLI = '''#!/usr/bin/python3
from datetime import date
import json, os, sys, time
from pathlib import Path
from urllib.parse import urlparse, parse_qs
home = Path(os.environ['SOCIAL_E2E_HOME'])
command, url, *args = sys.argv[1:]
assert os.environ.get('PO_TOKEN_ENABLED') == 'false'
assert 'PO_TOKEN_PROVIDER_URL' not in os.environ
with (home / 'calls').open('a') as f:
    print(json.dumps([command, url, args]), file=f)
uid = urlparse(url).path.strip('/').split('/')[0]
bvid = urlparse(url).path.strip('/').split('/')[-1]
p = int(parse_qs(urlparse(url).query).get('p', ['1'])[0])
if command == 'channel':
    data = {'channelId': uid, 'channelName': '林间系统笔记', 'avatarUrl': None}
elif command == 'list':
    (home / 'list-started').touch()
    if (home / 'restrict').exists():
        print(json.dumps({'ok': False, 'error': {'code': 'EXECUTION_FAILED', 'message': 'HTTP Error 412'}}))
        sys.exit(1)
    if (home / 'hold-list').exists():
        end = time.monotonic() + 40
        while not (home / 'release-list').exists():
            assert time.monotonic() < end
            time.sleep(.02)
    data = {'url': url, 'count': 0, 'entries': []}
elif command == 'info':
    n = 12 if bvid == 'BV1Jx411k7ez' else 1
    data = {'id': bvid if p == 1 else bvid + '_p' + str(p), 'uploader_id': '28471920',
            'uploader': '林间系统笔记', 'title': '【全12集】Linux 桌面环境与 systemd 运维从入门到排错实战教程',
            'webpage_url': url, 'upload_date': '20261220', 'duration': 665,
            'part_count': n, 'parts': [{'part': i, 'title': '分集 ' + str(i), 'duration': 665,
                'url': 'https://www.bilibili.com/video/' + bvid + '?p=' + str(i)} for i in range(1, n+1)],
            'view_count': 48920, 'like_count': 1842, 'comment_count': 312, 'live_status': 'not_live'}
elif command == 'download':
    assert '--transcript-only' in args and '--cpu' in args
    data = {'videoId': bvid if p == 1 else bvid + '_p' + str(p), 'channelId': '28471920',
            'channelName': '林间系统笔记', 'title': '指定分集', 'url': url,
            'observedMs': int(time.time()*1000), 'publishedDate': '2026-12-20',
            'text': 'P' + str(p) + ' 真实隔离库单集闭环正文。', 'language': 'zh-CN',
            'segments': [{'startMs': 1250, 'endMs': 5500, 'text': 'P' + str(p) + ' 真实隔离库单集闭环正文。'}]}
else:
    raise AssertionError(command)
print(json.dumps({'ok': True, 'data': data}))
'''


class TestBilibili(AppTest):
    def database(self):
        database, = self.home.glob('.tmp*/library.sqlite')
        self.assertEqual(database.parent.parent, self.home)
        return sqlite3.connect(database.as_uri() + '?mode=rw', uri=True)

    def install_cli(self):
        cli = self.home / 'ytd'
        cli.write_text(CLI)
        cli.chmod(0o700)

    def seed(self, all_favorites=False):
        self.resize_window(1440, 960)
        self.install_cli()
        with closing(self.database()) as db, db:
            account = db.execute('''INSERT INTO followed_accounts
                (platform,platform_user_id,handle,handle_key,display_name,profile_url,is_following,collection_enabled)
                VALUES ('bilibili',?,?,?,?,?,1,0)''',
                (UID, UID, UID, NAME, 'https://space.bilibili.com/' + UID)).lastrowid
            db.execute('INSERT INTO bilibili_channel_profiles VALUES (?,?,?)',
                       (UID, NAME, 'data:image/png;base64,' + base64.b64encode(png(42, 42)).decode()))
            for bvid, date, count, collected, duration in [
                (SINGLE, '2026-12-22', 1, [1], 336000),
                (MULTI, '2026-12-20', 12, [], 174000),
                (PARTIAL, '2026-12-18', 6, [1, 3], 495000),
            ]:
                db.execute('''INSERT INTO bilibili_videos (bvid,channel_id,channel_name,title,published_date,
                    source_url,duration_ms,cover,part_count,favorite_ms) VALUES (?,?,?,?,?,?,?,?,?,?)''',
                    (bvid, UID, NAME, TITLES[bvid], date, 'https://www.bilibili.com/video/' + bvid,
                     duration, png(320, 180), count, OBSERVED if bvid != MULTI else None))
                for p in range(1, count + 1):
                    text = f'P{p} 已采集的原文。\n保留原样末行。' if p in collected else None
                    segments = [{'start_ms': 1250, 'end_ms': 5500, 'text': text,
                                 'append': False, 'offsets': []}] if text else None
                    db.execute('''INSERT INTO bilibili_video_parts (bvid,part,video_id,part_title,
                        source_url,duration_ms,transcript,language,segments,search_text,collected_ms)
                        VALUES (?,?,?,?,?,?,?,?,?,?,?)''',
                        (bvid, p, bvid if p == 1 else f'{bvid}_p{p}', PART_TITLES[p-1] if count > 1 else '正片',
                         f'https://www.bilibili.com/video/{bvid}?p={p}', DURATIONS[p-1]*1000 if count > 1 else duration,
                         text, 'zh-CN' if text else None, json.dumps(segments) if segments else None,
                         text, OBSERVED if text else None))
                db.execute('INSERT INTO bilibili_metrics (bvid,observed_ms,views,likes,comments) VALUES (?,?,?,?,?)',
                           (bvid, OBSERVED, 48920, 1842, 312))
            db.execute('''INSERT INTO bilibili_channel_sync
                (account_id,initial_from_date,through_date,last_attempt_ms)
                VALUES (?,'2026-12-01','2026-12-20',?)''', (account, OBSERVED))
        if all_favorites:
            seed_youtube(self.home, favorites=True)
        self._js('location.reload()')
        self._wait('三条 B 站本地素材', lambda: self._js('''
            return [...document.querySelectorAll('aside nav details')].find(d =>
                d.firstElementChild.textContent.trim() === 'B 站')?.querySelector('button')?.innerText.includes('3');
        '''))
        return account

    def library(self):
        self._wait('B 站全部视频按钮', lambda: self._js('''
            const d = [...document.querySelectorAll('aside nav > details')].find(d =>
                d.firstElementChild.textContent.trim() === 'B 站');
            const b = d?.querySelector('button'); b?.click(); return !!b;
        '''))
        self._wait('B 站卡片', lambda: self._js('return document.querySelectorAll(".bilibili-library .tile").length === 3'))

    def open_video(self, bvid):
        self._js('document.querySelector(`[data-video-id="${arguments[0]}"]`).click()', bvid)
        self.wait_text('← 返回视频', TITLES[bvid])
        self._wait('阅读页本地封面', lambda: self._js(
            'return document.querySelector(".cover-launch img")?.naturalWidth === 320'))
        print('阅读封面几何：' + json.dumps(self._js('''
            const i=document.querySelector('.cover-launch img'), r=i.getBoundingClientRect(), s=getComputedStyle(i);
            return {width:r.width,height:r.height,display:s.display,visibility:s.visibility,opacity:s.opacity};
        ''')), flush=True)
        self._call('/execute/async', {'args': [], 'script': 'requestAnimationFrame(()=>requestAnimationFrame(()=>arguments[0](true)))'})

    def tasks(self):
        self.click_prefix('采集任务')
        self.click('B 站')
        self.wait_text('当前没有运行中的 B 站采集任务')

    def reference(self, route, selectors, *, geometry=True):
        """在同一 WebKit 引擎/视口中载入定稿，核对当前真实 Vue 的布局和计算样式。"""
        props = ['fontSize', 'fontWeight', 'lineHeight', 'color', 'backgroundColor', 'borderRadius',
                 'paddingTop', 'paddingRight', 'paddingBottom', 'paddingLeft', 'columnGap', 'rowGap']
        actual = self._js('''
            return arguments[0].map(s => {
                const el = document.querySelector(s); if (!el) throw Error('缺少 ' + s);
                const r = el.getBoundingClientRect(), c = getComputedStyle(el);
                return {selector:s, rect:[r.x,r.y,r.width,r.height],
                    style:Object.fromEntries(arguments[1].map(p => [p,c[p]]))};
            });
        ''', list(selectors), props)
        prototype = (DESKTOP.parent / 'docs/原型/B站接入.html').read_text()
        self._js('''
            const f = document.createElement('iframe'); f.id = 'bili-design-reference';
            f.style.cssText = `position:fixed;left:0;top:0;width:${innerWidth}px;height:${innerHeight}px;border:0;z-index:99999;background:white`;
            f.srcdoc = arguments[0]; (document.querySelector('dialog[open]') ?? document.body).append(f);
        ''', prototype)
        try:
            self._wait('定稿原型脚本载入', lambda: self._js('''
                const w = document.querySelector('#bili-design-reference').contentWindow;
                return !!w.document.querySelector('#main-pane .tile');
            '''))
            self._js('''
                const w = document.querySelector('#bili-design-reference').contentWindow;
                w.location.hash = arguments[0] === 'drawer' ? 'history' : arguments[0];
                w.eval(arguments[0] === 'drawer' ? 'applyHash(); openTaskDrawer(204)' : 'applyHash()');
            ''', route)
            self._wait('定稿目标屏', lambda: self._js('''
                const d = document.querySelector('#bili-design-reference').contentDocument;
                return arguments[0].every(s => d.querySelector(s));
            ''', list(selectors.values())))
            expected = self._js('''
                const w = document.querySelector('#bili-design-reference').contentWindow;
                return arguments[0].map(s => {
                    const el = w.document.querySelector(s), r = el.getBoundingClientRect(), c = w.getComputedStyle(el);
                    return {rect:[r.x,r.y,r.width,r.height], style:Object.fromEntries(arguments[1].map(p => [p,c[p]]))};
                });
            ''', list(selectors.values()), props)
            self.screenshot('prototype-' + route)
        finally:
            self._js('document.querySelector("#bili-design-reference").remove()')
        report = []
        for a, e in zip(actual, expected):
            report.append({'selector': a['selector'], 'actual': a, 'expected': e})
        out = DESKTOP / '.local/e2e-screenshots' / (self.id() + '-' + route + '-geometry.json')
        out.write_text(json.dumps(report, ensure_ascii=False, indent=2))
        for a, e in zip(actual, expected):
            self.assertEqual(a['style'], e['style'], a['selector'])
            if geometry:
                for av, ev in zip(a['rect'], e['rect']):
                    self.assertAlmostEqual(av, ev, delta=1, msg=a['selector'])

    def test_library_and_reader_design_and_single_part_closure(self):
        self.seed()
        self.library()
        self.assertEqual(self._js('''return [...document.querySelectorAll('.bilibili-library .videofilters > button')].map(b=>b.innerText)'''),
                         ['最新发布', '最多观看', '最多点赞', '最多评论', '重置'])
        self.assertEqual(self._js('''return [...document.querySelectorAll('.bilibili-library .tile')].map(t=>[
            t.querySelector('.open-video').dataset.videoId,t.querySelector('.uncollected-tag')?.innerText ?? null,
            t.querySelector('.part-badge')?.innerText ?? null]);'''),
                         [[SINGLE, None, None], [MULTI, '未采集', '选集 · 12集'], [PARTIAL, None, '选集 · 已采 2/6']])
        self._wait('真实 PNG 封面和头像均已解码', lambda: self._js('''
            return [...document.querySelectorAll('.bilibili-library .tile img')].length === 6 &&
                [...document.querySelectorAll('.bilibili-library .tile img')].every(i=>i.complete && i.naturalWidth>0);
        '''))
        self.screenshot('library')
        self.reference('library', {'.bilibili-library .vidhead': '.vidhead', '.bilibili-library .videofilters': '.videofilters',
                                  '.bilibili-library .gallery': '.gallery', '.bilibili-library .tile .cover': '.tile .cover',
                                  '.bilibili-library .part-badge': '.part-badge', '.bilibili-library .uncollected-tag': '.uncollected-tag'}, geometry=False)
        self.open_video(MULTI)
        self.screenshot('multi-uncollected')
        self.reference('reader-multi', {'.bili-multi-wrap': '.bili-multi-wrap', '.bili-main': '.bili-main',
            '.bili-side': '.bili-side', '.up-card': '.up-card', '.parts-panel': '.parts-panel',
            '.cover-stage': '.cover-stage', '.cover-launch': '.cover-launch', '.uncollected-box': '.uncollected-box'})
        self.assertEqual(self._js('return [...document.querySelectorAll(".uncollected-box button")].map(b=>b.innerText)'),
                         ['采集此集（P1）', '在 B 站观看此集 ↗'])
        self.assertTrue(self._js('return document.querySelector(".source-link").innerText.endsWith("?p=1 ↗")'))
        with self.observe('collect_content') as collected:
            self._js('document.querySelectorAll(".part-collect-btn")[2].click()')
        self.assertTrue(collected.ok, collected.error)
        self.assertEqual(collected.args['request'], {'mode': 'bilibiliPart', 'bvid': MULTI, 'part': 3})
        self.wait_text('P3 真实隔离库单集闭环正文。', '已采 1/12', '在 B 站观看 P3 ↗')
        self.assertEqual(self._js('return document.querySelectorAll(".part-tag-done").length'), 1)
        self.screenshot('multi-p3-collected')
        with closing(self.database()) as db:
            self.assertEqual(db.execute('SELECT part FROM bilibili_video_parts WHERE bvid=? AND collected_ms IS NOT NULL',
                                        (MULTI,)).fetchall(), [(3,)])
            self.assertEqual(db.execute('SELECT through_date,last_attempt_ms FROM bilibili_channel_sync').fetchall(),
                             [('2026-12-20', OBSERVED)])
        calls = [json.loads(line) for line in (self.home / 'calls').read_text().splitlines()]
        self.assertEqual([c[1] for c in calls if c[0] == 'download'],
                         ['https://www.bilibili.com/video/' + MULTI + '?p=3'])
        self.click('← 返回视频')
        self._wait('网格角标立即更新', lambda: self._js('''
            const tile = document.querySelector(`[data-video-id="${arguments[0]}"]`);
            return tile?.querySelector('.part-badge')?.innerText === '选集 · 已采 1/12' && !tile.querySelector('.uncollected-tag');
        ''', MULTI))
        self.open_video(SINGLE)
        self.wait_text('P1 已采集的原文。', '保留原样末行。', '00:01.250')
        self.assertEqual(self._js('''return getComputedStyle(document.querySelector('.bilibili-library .reading')).maxWidth'''), '820px')
        self.assertEqual(self._js('''return [document.querySelectorAll('iframe,video,.youtube-playback').length,
            document.querySelectorAll('.transcript-body button').length,
            document.querySelector('.transcript-head .pill').innerText]'''), [0, 0, '已采集 · zh-CN'])
        self.screenshot('single')
        self.reference('reader-single', {'.reading': '.reading', '.reading h2': '.reading h2',
            '.reading .by-bar': '.reading .by-bar', '.reading .cover-stage': '.reading .cover-stage',
            '.reading .jump-pill': '.reading .jump-pill', '.transcript-section': '.transcript-section'}, geometry=False)
        self._js('document.querySelector(".reading summary").click()')
        self.assertEqual(self._js('return [...document.querySelectorAll(".reading th")].map(t=>t.innerText)'),
                         ['更新时间', '播放', '点赞', '评论'])
        self.screenshot('single-history')

    def test_search_single_day_and_all_four_sort_requests(self):
        self.seed()
        self.library()
        with self.observe('list_bilibili_videos') as searched:
            self.fill('搜索标题、UP 主（支持拼音）', 'SQLite')
        self.assertTrue(searched.ok, searched.error)
        self.assertEqual([v['bvid'] for v in searched.data], [PARTIAL])
        self.click('重置')
        self.assertEqual(self._js('return document.querySelectorAll(".bilibili-library select").length'), 0)
        with self.observe('list_bilibili_videos') as day:
            self.click('发布日期')
            self._wait('2026-12-20', lambda: self._js('''
                const option = [...document.querySelectorAll('[role=listbox][aria-label="发布日期"] [role=option]')]
                    .find(el => el.title === '2026-12-20');
                option?.click();
                return !!option;
            '''))
        self.assertEqual(day.args['query']['fromDate'], '2026-12-20')
        self.assertEqual(day.args['query']['toDate'], '2026-12-20')
        self.assertEqual([v['bvid'] for v in day.data], [MULTI])
        self.click('重置')
        with self.observe('list_bilibili_videos') as pinyin:
            self.fill('搜索标题、UP 主（支持拼音）', 'linjian')
        self.assertCountEqual([v['bvid'] for v in pinyin.data], [SINGLE,MULTI,PARTIAL])
        for label, sort in [('最多观看','views'),('最多点赞','likes'),('最多评论','comments'),('最新发布','published')]:
            with self.observe('list_bilibili_videos') as sorted_videos:
                self.click(label)
            self.assertTrue(sorted_videos.ok, sorted_videos.error)
            self.assertEqual(sorted_videos.args['query']['sort'], sort)
        self.screenshot('pinyin-search')

    def test_link_placeholder_specified_part_and_duplicate_feedback(self):
        self.install_cli()
        self.resize_window(1440,960)
        self.tasks()
        def submit(url):
            self.click('＋ 发起采集')
            self.click('粘贴链接')
            self.fill('视频链接（自动识别 X / YouTube / B 站，无需先关注）', url)
            with self.observe('collect_content') as result:
                self.click('开始采集')
            self.assertTrue(result.ok,result.error)
            return result
        submit('https://www.bilibili.com/video/' + MULTI)
        self.wait_text('识别为多 P 选集视频（未指定分集）','该分集尚未采集逐字稿','已采 0/12')
        calls = [json.loads(s) for s in (self.home/'calls').read_text().splitlines()]
        self.assertEqual([c[0] for c in calls], ['info'])
        self.screenshot('link-placeholder')
        self.click_prefix('采集任务')
        submit('https://www.bilibili.com/video/' + MULTI + '?p=8')
        self.wait_text('P8 真实隔离库单集闭环正文。','P8 逐字稿采集完成','已采 1/12')
        self.screenshot('link-p8')
        self.click_prefix('采集任务')
        repeated = submit('https://www.bilibili.com/video/' + MULTI + '?p=8')
        self.assertTrue(repeated.data['existing'])
        self.wait_text('P8 已归档，已直接打开（不重复转写）')
        calls = [json.loads(s) for s in (self.home/'calls').read_text().splitlines()]
        self.assertEqual(len([c for c in calls if c[0]=='download']),1)
        with closing(self.database()) as db:
            self.assertEqual(db.execute('SELECT count(*) FROM followed_accounts').fetchone(),(0,))
            self.assertEqual(db.execute('SELECT part FROM bilibili_video_parts WHERE collected_ms IS NOT NULL').fetchall(),[(8,)])

    def test_settings_gpu_and_cookies_drafts_are_isolated(self):
        self.seed()
        self.tasks()
        self.click('采集配置')
        self._wait('自动定位 B 站段', lambda: self._js('''
            const s=document.querySelector('#section-bilibili'), p=s?.closest('.scroll');
            return s && p.scrollTop > 0 && s.getBoundingClientRect().top >= p.getBoundingClientRect().top &&
                s.getBoundingClientRect().top < p.getBoundingClientRect().top + p.clientHeight * .2;
        '''))
        self.assertEqual(self._js('return [...document.querySelectorAll(".config-body > section h2")].map(e=>e.innerText)'),
                         ['浏览器连接', 'X 推特采集', 'YouTube 采集', 'B 站采集'])
        dimensions = self._js('''return ['youtube','bilibili'].map(p=>{
            const b=[...document.querySelectorAll(`#section-${p} input[type=checkbox]`)].at(-1);
            const s=getComputedStyle(b), r=b.getBoundingClientRect();
            return {platform:p,checked:b.checked,indeterminate:b.indeterminate,width:r.width,height:r.height,
                appearance:s.appearance,padding:s.padding,background:s.backgroundImage};
        });''')
        print('GPU 复选框实际尺寸：' + json.dumps(dimensions, ensure_ascii=False), flush=True)
        self.screenshot('config-before-toggle')
        self.reference('config', {'.bilibili-tasks #section-bilibili': '#section-bilibili',
            '.bilibili-tasks #section-bilibili h2': '#section-bilibili h2',
            '.bilibili-tasks #section-bilibili .scope h3': '#section-bilibili .scope h3',
            '.bilibili-tasks .config-foot': '.config-foot'}, geometry=False)
        self.assertEqual([(d['width'],d['height'],d['indeterminate']) for d in dimensions], [(14,14,False)]*2)
        self._js('document.querySelector("#section-bilibili input[type=checkbox]").click()')
        with self.observe('save_collection_settings') as saved:
            self.click('保存配置')
        self.assertTrue(saved.ok, saved.error)
        self.assertTrue(saved.args['plan']['bilibili']['useGpu'])
        self.assertFalse(saved.args['plan']['youtube']['useGpu'])
        self._wait('勾选后方框包含对勾图像', lambda: self._js('''
            return getComputedStyle(document.querySelector('#section-bilibili input[type=checkbox]')).backgroundImage.includes('data:image/svg+xml');
        '''))
        self.screenshot('config-checked')
        # Prepare only credential paths in this case's private config; no real credentials are used.
        config, = self.home.glob('.tmp*/browser.json')
        data = json.loads(config.read_text())
        youtube, bilibili = self.home/'youtube-only.txt', self.home/'bilibili-only.txt'
        youtube.write_text('# Netscape HTTP Cookie File\n')
        bilibili.write_text('# Netscape HTTP Cookie File\n')
        data['schedule']['youtube_cookies'] = str(youtube)
        data['schedule']['bilibili_cookies'] = str(bilibili)
        config.write_text(json.dumps(data))
        self.click('当前任务')
        self.click('采集配置')
        self.wait_text('bilibili-only.txt', 'youtube-only.txt')
        self._js('document.querySelector("#section-bilibili .cookie-name").nextElementSibling.click()')
        self.assertEqual(json.loads(config.read_text())['schedule']['bilibili_cookies'], str(bilibili))
        self.click('YouTube')
        self.click('B 站')
        self.assertEqual(self._js('return document.querySelector("#section-bilibili .cookie-name").innerText'), '未选择文件')
        self.click('放弃修改')
        self.wait_text('bilibili-only.txt')
        self._js('document.querySelector("#section-bilibili .cookie-name").nextElementSibling.click()')
        with self.observe('save_collection_settings') as clear:
            self.click('保存配置')
        self.assertTrue(clear.ok, clear.error)
        data = json.loads(config.read_text())['schedule']
        self.assertIsNone(data.get('bilibili_cookies'))
        self.assertEqual(data['youtube_cookies'], str(youtube))
        self.assertTrue(youtube.exists() and bilibili.exists())
        self.screenshot('config-cookies-isolated')

    def test_follow_preview_order_edit_and_paused_manual_collect(self):
        self.install_cli()
        self.resize_window(1440, 960)
        self.click_prefix('关注管理')
        self.click('B 站 0')
        self.click('＋ 添加关注')
        with self.observe('preview_bilibili_profile') as preview:
            self.fill('主页链接', 'https://space.bilibili.com/' + UID + '/upload/video?keyword=test')
        self.assertTrue(preview.ok, preview.error)
        self.wait_text('B 站 · ' + NAME)
        self.assertEqual(self._js('return document.querySelector("#preview").innerText'), 'B 站 · ' + NAME)
        self.assertFalse(self._js('return document.querySelector("input[name=bilibili-on]").checked'))
        self.assertTrue(self._js('''const b=document.querySelector("input[name=bilibili-on]"), r=b.getBoundingClientRect();
            return b.classList.contains("choice-control") && getComputedStyle(b).appearance==="none" &&
                Math.abs(r.width-14)<=1 && Math.abs(r.height-14)<=1;'''))
        self.screenshot('follow-preview')
        with self.observe('follow') as followed:
            self.click('保存')
        self.assertTrue(followed.ok, followed.error)
        self.assertFalse(followed.args['bilibiliEnabled'])
        self.wait_text(NAME, '已暂停')
        self.assertEqual(self._js('return document.querySelectorAll(".bilibili-follows select").length'), 0)
        self.assertIsNotNone(self._find('采集状态', 'button'))
        self.assertEqual(self._js('return [...document.querySelectorAll("#accounts .buttons button")].map(b=>b.innerText)'),
                         ['视频', '采集', '启用', '刷新', '编辑', '取消关注'])
        self.screenshot('follows')
        self.reference('follows', {'.bilibili-follows header': 'main > header',
            '.bilibili-follows .bar': 'main > .bar', '.bilibili-follows .roster th': '.roster th'}, geometry=False)
        self.click('编辑')
        self.assertEqual(self._js('return document.querySelector("dialog[open] form > p").innerText'), 'B 站 · ' + NAME)
        self.screenshot('follow-edit')
        self.click('取消')
        self.click('采集')
        self.wait_text('全部 B 站 UP 主（1）', '指定 UP 主', '已选 1 个 UP 主', '定时已暂停')
        self.assertEqual(self.value('采集范围'), '1')
        self.assertEqual(self._js('return [...document.querySelectorAll("dialog[open] .end button")].map(b=>b.innerText)'),
                         ['取消', '开始采集'])
        self.assertEqual(self._js('return document.querySelectorAll("dialog[open] select").length'), 0)
        self.assertTrue(self._js('''return [...document.querySelectorAll("dialog[open] input[type=radio], dialog[open] input[type=checkbox]")]
            .every(el=>{const r=el.getBoundingClientRect(); return el.classList.contains("choice-control") &&
                getComputedStyle(el).appearance==="none" && Math.abs(r.width-14)<=1 && Math.abs(r.height-14)<=1;});'''))
        self.screenshot('collect-authors')
        self.reference('collect', {'dialog[open]': '#collect-dialog', 'dialog[open] h2': '#collect-dialog h2',
            'dialog[open] .end': '#collect-dialog .end'}, geometry=False)
        self.click('粘贴链接')
        self.assertEqual(self._js('return document.querySelectorAll("dialog[open] .demo-examples button").length'), 0)
        self.fill('视频链接（自动识别 X / YouTube / B 站，无需先关注）', 'https://space.bilibili.com/' + UID + '/lists/12345?type=season')
        self.click('开始采集')
        self.wait_text('不支持 B 站合集或系列链接，请粘贴单个视频网址。')
        self.screenshot('collect-rejected')
        self.click('取消')
        self.click_prefix('关注管理')
        with self.observe('refresh_bilibili_profile') as refreshed:
            self.click('刷新')
        self.assertTrue(refreshed.ok, refreshed.error)
        self.click('启用')
        self._wait('UP 主已启用', lambda: self._js('return document.querySelector("#accounts .live").innerText === "已启用"'))
        self.assertEqual(self._js('return [...document.querySelectorAll("#accounts .buttons button")].map(b=>b.innerText)'),
                         ['视频', '采集', '暂停', '刷新', '编辑', '取消关注'])

    def test_task_history_placeholders_restrictions_retry_and_resolved(self):
        account = self.seed()
        with closing(self.database()) as db, db:
            task = db.execute('''INSERT INTO bilibili_tasks(kind,trigger,planned_ms,started_ms,ended_ms,status)
                VALUES ('channels','scheduled',?,?,?,'partial')''', (OBSERVED, OBSERVED, OBSERVED+1)).lastrowid
            db.execute('''INSERT INTO bilibili_attempts(task_id,sequence,stage,account_id,channel_id,target_name,
                from_date,to_date,automatic_retry,status,added,placeholders_added,complete_scan,reason,restrictions)
                VALUES (?,1,'channel',?,?,?,'2026-12-20','2027-01-01',0,'partial',1,1,0,?,?)''',
                (task,account,UID,NAME,'HTTP 412 / 访问频繁，请检查 B 站 Cookies',
                 json.dumps([{'at_ms':OBSERVED,'reason':'http412','paused':True}])))
        self.tasks()
        self.screenshot('tasks-idle')
        def idle_metrics():
            return self._js('''
                const idle=[...document.querySelectorAll('.idle')].find(el=>el.getBoundingClientRect().width>0);
                const h2=idle.querySelector('h2'), p=idle.querySelector('p'),
                    btn=idle.querySelector('.idle-actions button.primary'), icon=idle.querySelector('.idle-icon'),
                    sep=document.querySelector('.task-head .muted');
                return {
                    sep: sep?.textContent?.trim(),
                    h2Size: getComputedStyle(h2).fontSize, h2Weight: getComputedStyle(h2).fontWeight,
                    pSize: getComputedStyle(p).fontSize,
                    btnHeight: Math.round(btn.getBoundingClientRect().height),
                    iconW: Math.round(icon.getBoundingClientRect().width),
                };
            ''')
        bili_idle = idle_metrics()
        self.click('X')
        x_idle = idle_metrics()
        self.click('YouTube')
        yt_idle = idle_metrics()
        self.click('B 站')
        self.assertEqual(bili_idle['sep'], '/')
        self.assertEqual(bili_idle, x_idle)
        self.assertEqual(bili_idle, yt_idle)
        self.reference('tasks', {'.bilibili-tasks .task-tabs': '.task-tabs',
            '.bilibili-tasks .task-tabs button.on': '.task-tabs button.on',
            '.bilibili-tasks .idle-icon': '.idle-icon'}, geometry=False)
        self.click('历史记录')
        self.assertEqual(self._js('return document.querySelectorAll(".bilibili-pane select, .bilibili-pane input[type=date]").length'), 0)
        self.wait_text('部分失败', '多 P 占位 1 条')
        self.assertEqual(self._js('return [...document.querySelectorAll(".bilibili-pane .history th")].map(e=>e.innerText)'),
                         ['执行时间','任务类型','触发','状态','执行结果','操作'])
        self.screenshot('history')
        self.reference('history', {'.bilibili-pane .history th': '.history th', '.bilibili-pane .history .pill': '.history .pill'}, geometry=False)
        with self.observe('bilibili_details') as detail:
            self.click('详情')
        self.assertTrue(detail.ok, detail.error)
        self.assertEqual(detail.data['attempts'][0]['result']['placeholdersAdded'], 1)
        self.wait_text('HTTP 412', 'B 站 Cookies', '补采失败项', '多 P 占位 1 条')
        self.assertEqual(self._js('return [...document.querySelectorAll("dialog[open] th")].map(t=>t.innerText)'),
                         ['对象','自然日范围','状态','结果 / 原因'])
        self.screenshot('history-412-drawer')
        self.reference('drawer', {'dialog[open] table': '#detail-drawer table',
            'dialog[open] th': '#detail-drawer th', 'dialog[open] td': '#detail-drawer td'}, geometry=False)
        self.assertTrue(self._js('''return [...document.querySelectorAll('dialog[open] th, dialog[open] td')]
            .every(el=>el.scrollWidth<=el.clientWidth+1 && getComputedStyle(el).textOverflow==='clip');'''))
        with self.observe('collect_content') as retry:
            self.click('补采失败项')
        self.assertTrue(retry.ok, retry.error)
        self.assertEqual(retry.args['request'], {'mode':'bilibiliRetry','taskId':task})
        self.wait_text('已解决', f'补采自 #{task}')
        self.screenshot('history-resolved')
        with closing(self.database()) as db:
            self.assertEqual(db.execute('SELECT status FROM bilibili_tasks WHERE id=?',(task,)).fetchone(), ('partial',))
            self.assertEqual(db.execute('SELECT source_task_id,status FROM bilibili_tasks WHERE trigger="retry"').fetchall(),
                             [(task,'success')])

    def start_channel_run(self):
        self.click('＋ 发起采集')
        self.click('开始采集')
        self._wait('真实 ytd 投稿请求已开始', (self.home/'list-started').exists)

    def test_real_running_pause_continue_and_stop(self):
        self.seed()
        with closing(self.database()) as db, db:
            db.execute('''INSERT INTO followed_accounts
                (platform,platform_user_id,handle,handle_key,display_name,profile_url,is_following,collection_enabled)
                VALUES ('bilibili','60192834','60192834','60192834','第二个 UP 主','https://space.bilibili.com/60192834',1,0)''')
        (self.home/'hold-list').touch()
        self.tasks()
        self.start_channel_run()
        self.wait_text('暂停采集','终止采集')
        self.screenshot('running')
        with self.observe('control_bilibili_run') as pause:
            self.click('暂停采集')
        self.assertTrue(pause.ok,pause.error)
        (self.home/'release-list').touch()
        self.wait_text('已暂停','继续采集')
        self.screenshot('paused')
        with self.observe('control_bilibili_run') as resume:
            self.click('继续采集')
        self.assertTrue(resume.ok,resume.error)
        self.wait_text('当前没有运行中的 B 站采集任务',timeout=30)
        with closing(self.database()) as db:
            self.assertEqual(db.execute('SELECT status FROM bilibili_tasks').fetchall(), [('success',)])

    def test_real_412_cooldown_countdown_and_termination(self):
        self.seed()
        (self.home/'restrict').touch()
        self.tasks()
        self.start_channel_run()
        self.wait_text('等待重试','冷却剩余','B 站访问频繁或请求被平台拦截')
        before = self._js('return document.querySelector(".status-card .row").innerText')
        self._wait('真实冷却倒计时变化', lambda: self._js(
            'return document.querySelector(".status-card .row").innerText') != before, timeout=4)
        self.screenshot('cooldown')
        with self.observe('control_bilibili_run') as stop:
            self.click('终止采集')
        self.assertTrue(stop.ok,stop.error)
        self.wait_text('当前没有运行中的 B 站采集任务',timeout=15)
        self.click('历史记录')
        self.wait_text('已终止')
        self.click('详情')
        self.wait_text('B 站 Cookies','自动重试')
        self.screenshot('terminated-restriction')

    def test_four_favorites_persist_and_removal_preserves_materials(self):
        self.seed(all_favorites=True)
        self.click_prefix('我的收藏')
        for label in ('X 长文 3','X 短文 3','YouTube 2','B 站 2'):
            self.click(label)
            self.screenshot('favorites-' + ('bilibili' if label.startswith('B') else
                            'youtube' if label.startswith('YouTube') else 'posts' if '短' in label else 'articles'))
        self.assertTrue(self._js(r'''return [...document.querySelectorAll('aside .side button')]
            .some(b=>b.innerText.replace(/\s+/g,' ').trim()==='我的收藏 10')'''))
        self._js('location.reload()')
        self._wait('重载后四类收藏总数保持 10', lambda: self._js(r'''return [...document.querySelectorAll('aside .side button')]
            .some(b=>b.innerText.replace(/\s+/g,' ').trim()==='我的收藏 10')'''))
        self.click_prefix('我的收藏')
        self.click('B 站 2')
        self.screenshot('favorites-bilibili-reloaded')
        self.reference('favorites-bilibili', {'.bilibili-library .favhead': '.favhead',
            '.bilibili-library .favhead .sources': '.favhead .sources', '.bilibili-library .videofilters': '.videofilters'}, geometry=False)
        self._js('document.querySelector(`[data-video-id="${arguments[0]}"]`).click()', SINGLE)
        self.wait_text('保留原样末行。')
        with self.observe('set_bilibili_favorite') as removed:
            self.click('取消收藏')
        self.assertTrue(removed.ok,removed.error)
        self.wait_text('保留原样末行。')
        self.click('← 返回收藏')
        self.assertEqual(self._js('return [...document.querySelectorAll(".bilibili-library [data-video-id]")].map(e=>e.dataset.videoId)'), [PARTIAL])
        self.assertIsNotNone(self._find('B 站 1','button'))
        with closing(self.database()) as db:
            self.assertEqual(db.execute('SELECT count(*) FROM bilibili_videos').fetchone(),(3,))
            self.assertEqual(db.execute('SELECT count(*) FROM favorites').fetchone(),(3,))
            self.assertEqual(db.execute('SELECT count(*) FROM short_posts WHERE favorite_ms IS NOT NULL').fetchone(),(3,))
            self.assertEqual(db.execute('SELECT count(*) FROM youtube_videos WHERE favorite_ms IS NOT NULL').fetchone(),(2,))
