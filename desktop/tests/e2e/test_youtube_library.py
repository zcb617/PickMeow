"""Read synthetic archived YouTube transcripts using real desktop IPC, without platform traffic."""
import base64
from contextlib import closing
import json
import sqlite3
import subprocess

from app import AppTest

CHANNEL = 'UC' + 'A' * 22
OTHER = 'UC' + 'B' * 22
PUBLISHED = '2025-08-18'
OBSERVED = 1755518400000
FLOAT_LABEL = '切换页面时自动以小窗继续播放视频'
PIXEL = base64.b64decode(
    'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC'
)


def seed_library(home, favorites=False):
    database, = home.glob('.tmp*/library.sqlite')
    with closing(sqlite3.connect(database.as_uri() + '?mode=rw', uri=True)) as db, db:
        channels = {}
        for channel, handle in [(CHANNEL, 'boxdemo'), (None, 'unbound')]:
            channels[handle] = db.execute('''
                INSERT INTO followed_accounts (platform,platform_user_id,handle,handle_key,
                    display_name,profile_url,is_following,collection_enabled)
                VALUES ('youtube',?,?,?,?,?,1,0)
            ''', (channel, handle, handle, f'关注 {handle}', f'https://www.youtube.com/@{handle}')).lastrowid

        def video(id, channel, name, title, published, text, duration=None, cover=None, segments=()):
            db.execute('''INSERT INTO youtube_videos (video_id,channel_id,channel_name,title,
                published_date,source_url,duration_ms,cover,transcript,segments)
                VALUES (?,?,?,?,?,?,?,?,?,?)''',
                (id, channel, name, title, published, f'https://www.youtube.com/watch?v={id}',
                 duration, cover, text, json.dumps(segments, ensure_ascii=False)))

        for i in range(24):
            id = f'video{i:06}'
            video(id, CHANNEL, '仓库样例', f'归档版本 {i:02}', PUBLISHED,
                  '拣货员核对订单。\n原文末行。', duration=74000, cover=PIXEL if i == 23 else None,
                  segments=[{'start_ms': 1250, 'end_ms': 5500, 'text': '拣货员核对订单。', 'append': False, 'offsets': []}])
            db.execute('INSERT INTO youtube_metrics (video_id,observed_ms,views,likes) VALUES (?,?,?,0)',
                       (id, OBSERVED + 2000, i * 91))
        # An intentionally invalid ID makes explicit source opening and manual sync reject before any I/O.
        video('invalid', OTHER, '互动作业', '互动回归样本', '2025-08-16', '无时间戳原文。')
        db.executemany('''INSERT INTO youtube_metrics (video_id,observed_ms,views,likes,comments)
                          VALUES ('invalid',?,?,?,?)''',
                       [(OBSERVED, 11, 5, 7), (OBSERVED + 1000, 12, None, 0)])
        if favorites:
            seed_favorites(db, home)
    return channels


def seed_favorites(db, home):
    def post(id, text, name, handle, quote=None):
        return {'id': id, 'text': text, 'url': f'https://x.com/{handle}/status/{id}',
                'published_ms': OBSERVED + int(id), 'media': [], 'metrics': {'likes': 17},
                'author': {'handle': handle, 'name': name}, 'quote': quote}

    relay = db.execute('''INSERT INTO followed_accounts (platform,handle,handle_key,display_name,
        profile_url,is_following,collection_enabled) VALUES ('x','relay','relay','转载者甲',
        'https://x.com/relay',1,0)''').lastrowid
    for id in ('7', '8', '9'):
        db.execute('''INSERT INTO articles (article_id,source_url,author_handle,author_name,title,
            body,content_state,archive_root,relative_dir) VALUES (?,?,'@demo','长文作者',?,?,'full',?,'归档')''',
            (id, f'https://x.com/demo/status/{id}', f'长文收藏 {id}', f'长文正文 {id}', str(home)))
        db.execute("INSERT INTO blocks (article_id,position,kind,text_content) VALUES (?,0,'text',?)",
                   (id, f'长文正文 {id}'))
        db.execute('INSERT INTO favorites (article_id,saved_ms) VALUES (?,?)', (id, OBSERVED))
        quoted = post('99', '引用锚点原文', '被引用甲', 'quote') if id == '7' else None
        entry = post(id, f'原帖正文 {id}', f'作者 {id}', f'post{id}', quote=quoted)
        db.execute('INSERT INTO short_posts (post_id,payload,favorite_ms) VALUES (?,?,?)',
                   (id, json.dumps(entry, ensure_ascii=False), OBSERVED))
    db.execute("INSERT INTO short_post_sources (post_id,account_id,reposted_by_json) VALUES ('7',?,?)",
               (relay, json.dumps({'handle': 'relay', 'name': '转载者甲'}, ensure_ascii=False)))
    db.execute("UPDATE youtube_videos SET favorite_ms=? WHERE video_id IN ('video000023','video000022')", (OBSERVED,))


class TestYoutubeLibrary(AppTest):
    def seed_library(self, favorites=False):
        accounts = seed_library(self.home, favorites=favorites)
        self._js('location.reload()')
        self._wait('全部视频已载入', lambda: self._js(r'''
            return [...document.querySelectorAll('nav button')]
              .some(button => /全部视频\s+25/.test(button.innerText));
        '''))
        return accounts

    def open_youtube_library(self):
        button = self._wait('YouTube 全部视频', lambda: self._js('''
            const group = [...document.querySelectorAll('aside nav > details')]
                .find(d => d.firstElementChild.textContent.trim() === 'YouTube');
            return group?.querySelector('button') ?? null;
        '''))
        self._call(f"/element/{button['element-6066-11e4-a52e-4f735466cecf']}/click", {})

    def favorite_total(self, expected):
        return self._js(r'''
            return [...document.querySelectorAll('button')].find(button =>
              button.getClientRects().length && button.innerText.trim().replace(/\s+/g, ' ') === '我的收藏 ' + arguments[0]) || null;
        ''', expected)

    def filtered_ids(self):
        # Walk the virtual grid in display order, then restore the original position.
        return self._call('/execute/async', {'args': [], 'script': '''
            const done = arguments[0], grid = document.querySelector('.gallery');
            if (!grid?.clientHeight) return done([]);
            const top = grid.scrollTop, ids = new Set();
            function move(y, next) {
              grid.scrollTop = y;
              requestAnimationFrame(() => requestAnimationFrame(next));
            }
            function collect() {
              grid.querySelectorAll('[data-video-id]').forEach(b => ids.add(b.dataset.videoId));
              if (grid.scrollTop + grid.clientHeight >= grid.scrollHeight - 1)
                move(top, () => done([...ids]));
              else move(grid.scrollTop + grid.clientHeight, collect);
            }
            move(0, collect);
        '''})

    def scroll_to_end(self):
        self._wait('滚动至最后一排', lambda: self._js('''
            const grid = document.querySelector('.gallery');
            if (!grid?.querySelector('.tile')) return false;
            grid.scrollTop = grid.scrollHeight;
            return !grid.lastElementChild.classList.contains('grid-space');
        '''))

    def select_option(self, control, label):
        self.click(control)
        option = self._wait(label, lambda: self._find(label, '[role=option] .text'))
        self._call(f"/element/{option['element-6066-11e4-a52e-4f735466cecf']}/click", {})
        self._wait(control, lambda: not self._find(control, '[role=listbox]'))

    def test_local_channel_avatar_in_library_favorites_and_reader(self):
        self.seed_library(favorites=True)
        database, = self.home.glob('.tmp*/library.sqlite')
        avatar = 'data:image/png;base64,' + base64.b64encode(PIXEL).decode()
        with closing(sqlite3.connect(database)) as db, db:
            db.execute('INSERT INTO youtube_channel_profiles VALUES (?,?,?)', (CHANNEL, '仓库样例', avatar))
        def local_avatar(selector):
            self._wait('本地头像', lambda: self._js('''
                const img = document.querySelector(arguments[0] + ' img.avatar');
                return img && img.src === arguments[1] && img.naturalWidth === 1;
            ''', selector, avatar))
        self.open_youtube_library()
        local_avatar('.tile')
        self.click_prefix('我的收藏')
        self.click('YouTube 2')
        local_avatar('.tile')
        self.click('阅读逐字稿：归档版本 23')
        local_avatar('.reading')

    def test_favorites_use_shared_dropdowns(self):
        self.seed_library(favorites=True)
        self.click_prefix('我的收藏')
        for tab in ('X 长文 3', 'X 短文 3'):
            self.click(tab)
            self.select_option('筛选作者', '全部作者')
        self.click('YouTube 2')
        self.select_option('按频道筛选', '全部频道')
        self.select_option('发布日期', '全部日期')

    def test_sidebar_keeps_tree_and_size_across_all_five_pages(self):
        self.seed_library()

        def sidebar():
            return self._js('''
                const nav = document.querySelector('aside nav');
                const items = document.querySelectorAll('aside header, aside nav, aside summary, aside .side button');
                return [nav.scrollTop, [...nav.querySelectorAll('details')].map(d => d.open),
                    [...items].map(el => [el.offsetWidth, el.offsetHeight, getComputedStyle(el).fontSize])];
            ''')

        for width, collapse_x in [(1200, False), (900, True)]:
            self.resize_window(width, 640)
            self.open_youtube_library()
            self._js('''
                const nav = document.querySelector('aside nav');
                nav.querySelector('details').open = !arguments[0];
                nav.querySelectorAll('.branch').forEach(branch => branch.open = true);
                nav.scrollTop = 50;
            ''', collapse_x)
            expected = sidebar()
            for page in ('我的收藏', '采集任务', '关注管理', '接口服务', '系统设置'):
                with self.subTest(width=width, page=page):
                    self.click_prefix(page)
                    self.assertEqual(sidebar(), expected)

    def test_directory_arrows_match_in_x_and_youtube(self):
        self.seed_library()
        for label in ('全部文章', '全部视频'):
            if label == '全部视频':
                self.open_youtube_library()
            else:
                self.click_prefix(label)
            self._wait(label + '目录箭头', lambda: self._js('''
                const items = [...document.querySelectorAll('aside nav summary')];
                return items.length === 9 && items.every(item => {
                    const arrow = getComputedStyle(item, '::before');
                    return getComputedStyle(item).listStyleType === 'none'
                        && arrow.borderRightStyle === 'solid'
                        && arrow.borderBottomStyle === 'solid'
                        && arrow.borderRightColor === 'rgb(99, 113, 132)'
                        && arrow.transform !== 'none'
                        && Math.sign(new DOMMatrix(arrow.transform).b) === (item.parentElement.open ? 1 : -1);
                });
            '''))

    def test_channel_pinyin_in_video_grid_and_reader(self):
        self.seed_library()
        database, = self.home.glob('.tmp*/library.sqlite')
        with closing(sqlite3.connect(database)) as db, db:
            db.execute('INSERT INTO youtube_channel_profiles VALUES (?,?,NULL)', (CHANNEL, 'Seven科技生活'))
            db.execute("UPDATE youtube_videos SET title='实力评测' WHERE video_id='video000000'")
            db.execute("UPDATE youtube_videos SET transcript='实力评测' WHERE video_id='video000001'")
        self.open_youtube_library()
        for term in ('实力', 'shili', 'sl', 'shiL', 'kej shili'):
            with self.observe('list_youtube_videos') as search:
                self.fill('搜索本地视频素材', term)
            self.assertEqual([item['id'] for item in search.data], ['video000000'])
        self.assertTrue(search.ok, search.error)
        self.assertEqual(search.data[0]['titleSpans'], [[0, 2]])
        self.assertEqual(search.data[0]['channelSpans'], [[5, 7]])
        self._wait('卡片高亮科技', lambda: self._js(
            'return document.querySelector(".channel-line mark")?.textContent === "科技"'))
        self._wait('标题高亮实力', lambda: self._js(
            'return document.querySelector(".tile b mark")?.textContent === "实力"'))
        self.click('阅读逐字稿：实力评测')
        self._wait('阅读页保留频道拼音高亮', lambda: self._js('''
            return document.querySelector('.reading h2 mark')?.textContent === '实力' &&
              [...document.querySelectorAll('.reading mark')].some(m => m.textContent === '科技');
        '''))

    def test_virtual_grid_tracks_available_space_and_keeps_video_across_reflow(self):
        self.resize_window(1200, 800)
        self.seed_library()
        database, = self.home.glob('.tmp*/library.sqlite')
        with closing(sqlite3.connect(database)) as db, db:
            db.executemany('''INSERT INTO youtube_videos (video_id,channel_id,channel_name,title,
                published_date,source_url,transcript,segments) VALUES (?,?,'样例',?,?,'url','text','[]')''',
                [(f'video{i:06}', CHANNEL, '长标题' * (1 + i % 11), PUBLISHED) for i in range(24, 87)])
        self.open_youtube_library()
        self._wait('刷新到 88 条', lambda: self._js(r'''
            return [...document.querySelectorAll('nav button')].some(b => /全部视频\s+88/.test(b.innerText));
        '''))
        self._js('const g=document.querySelector(".gallery"); g.scrollTop=g.scrollHeight*0.42;')
        position = '''
            const g = document.querySelector('.gallery'), rect = g.getBoundingClientRect();
            const cards = [...g.querySelectorAll('.tile')];
            const tile = cards.find(t => arguments[0] ? t.firstElementChild.dataset.videoId === arguments[0]
              : t.getBoundingClientRect().bottom > rect.top + 2);
            if (!tile || !g.firstElementChild.classList.contains('grid-space')) return null;
            return [tile.firstElementChild.dataset.videoId, tile.getBoundingClientRect().top - rect.top,
              getComputedStyle(g).gridTemplateColumns.split(' ').length, cards.length];
        '''
        self._wait('滚动到中段', lambda: self._js(position, None))
        self._call('/execute/async', {'args': [], 'script': '''
            const g = document.querySelector('.gallery'), tile = g.querySelectorAll('.tile')[3];
            g.scrollTop += tile.getBoundingClientRect().top - g.getBoundingClientRect().top + 40;
            requestAnimationFrame(() => requestAnimationFrame(() => arguments[0](true)));
        '''})
        def settled():
            state = self._js(position, None)
            return state and abs(state[1] + 40) <= 1 and state
        video, offset, columns, count = self._wait('首排裁切 40 像素', settled)
        self.assertLess(count, 88)
        self.assertEqual(columns, 3)
        for width, height, expected in [(920, 620, 2), (1200, 800, 3), (1200, 550, 3), (1200, 800, 3)]:
            self.resize_window(width, height)
            def anchored():
                state = self._js(position, video)
                return (state and state[2] == expected and abs(state[1] - offset) <= 1
                        and (state[3] < count if height == 550 else height != 800 or state[3] == count) and state)
            current = self._wait(f'{width}×{height} 重排后同一视频保留原位置', anchored)
            if height == 550:
                self.assertLess(current[3], count)
        # Open a visible card, change columns in the reader, then return to that video.
        selected = self._js('''
            const button = document.querySelectorAll('.gallery [data-video-id]')[7];
            button.click();
            return button.dataset.videoId;
        ''')
        self.wait_text('text')
        self.resize_window(920, 620)
        self.click('← 返回视频')
        self._wait('改变列数后返回原视频并恢复焦点', lambda: self._js('''
            const g = document.querySelector('.gallery').getBoundingClientRect();
            const b = document.activeElement;
            const rect = b.getBoundingClientRect();
            return b.dataset.videoId === arguments[0] && rect.top >= g.top && rect.bottom <= g.bottom;
        ''', selected))
        self.scroll_to_end()
        self.wait_text('互动回归样本')
        self.assertEqual(self.filtered_ids(), [f'video{i:06}' for i in range(87)] + ['invalid'])

    def test_search_filter_sort_cover_and_return_to_same_scroll_position(self):
        self.resize_window(1040, 700)
        self.seed_library()
        self.open_youtube_library()
        self.scroll_to_end()
        self.wait_text('归档版本 23', '互动回归样本')
        self.assertIsNone(self._find('打开原视频 ↗', 'button'))
        self.click('按频道筛选')
        self._wait('同一频道只列一次，未归档的关注仍可选', lambda: self._js('''
            const names = [...document.querySelectorAll('#author [role=option] .text')].map(o => o.textContent);
            return names.length === 4 && names.includes('关注 unbound') && names.includes('仓库样例')
                && names.includes('互动作业') && !names.includes('关注 boxdemo');
        '''))
        self.click('按频道筛选')
        with self.observe('list_youtube_videos') as search:
            self.fill('搜索本地视频素材', '仓库样例 归档')
        self.assertTrue(search.ok, search.error)
        self.assertEqual(search.args['query']['keyword'], '仓库样例 归档')
        ids = [f'video{i:06}' for i in range(24)]
        self._wait('标题和频道共同命中', lambda: self.filtered_ids() == ids)

        with self.observe('list_youtube_videos') as channel:
            self.select_option('按频道筛选', '仓库样例')
        self.assertTrue(channel.ok, channel.error)
        self.assertEqual(channel.args['query']['channelId'], CHANNEL)
        with self.observe('list_youtube_videos') as publication:
            self.select_option('发布日期', PUBLISHED)
        self.assertTrue(publication.ok, publication.error)
        self.assertEqual(publication.args['query']['fromDate'], PUBLISHED)
        self.assertEqual(publication.args['query']['toDate'], PUBLISHED)
        self.assertNotIn('fromMs', publication.args['query'])
        self.click('最多观看')
        self._wait('按播放量降序', lambda: self.filtered_ids() == ids[::-1])
        self._wait('从本地字节展示真实封面', lambda: self._js('''
            return document.querySelector('[data-video-id="video000023"] img')?.naturalWidth === 1;
        '''))

        self._js('const grid = document.querySelector(".gallery"); grid.scrollTop = grid.scrollHeight / 2;')
        self._wait('中间视频进入渲染范围', lambda: self._find('阅读逐字稿：归档版本 11', 'button', True))
        top, id, label = self._js('''
            const grid = document.querySelector('[aria-label="视频素材"]');
            const viewport = grid.getBoundingClientRect();
            const button = [...grid.querySelectorAll('[data-video-id]')].find(item => {
              const { top, bottom } = item.getBoundingClientRect();
              return top >= viewport.top && bottom <= viewport.bottom;
            });
            return [grid.scrollTop, button.dataset.videoId, button.getAttribute('aria-label')];
        ''')
        self.assertGreater(top, 0)
        with self.observe('get_youtube_video') as detail:
            self.click(label)
        self.assertTrue(detail.ok, detail.error)
        self.assertEqual(detail.args['id'], id)
        self.assertEqual(detail.data['summary']['publishedDate'], PUBLISHED)
        self.assertNotIn('publishedMs', detail.data['summary'])
        self.wait_text('拣货员核对订单。', '原文末行。', '00:00:01.250', f'{PUBLISHED} 发布')
        self.assertIsNone(self._js('return document.querySelector(".transcript mark");'))
        self._js("window.dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape'}))")
        self._wait('恢复原网格位置与焦点', lambda: self._js('''
            return document.querySelector('[aria-label="视频素材"]').scrollTop === arguments[0]
              && document.activeElement.dataset.videoId === arguments[1];
        ''', top, id))
        self.assertEqual(self.value('搜索本地视频素材'), '仓库样例 归档')
        self.assertEqual(self.filtered_ids(), ids[::-1])
        self.click(label)
        self.click('← 返回视频')
        self._wait('按钮返回时恢复网格', lambda: self._js('''
            return document.querySelector('[aria-label="视频素材"]').scrollTop === arguments[0];
        ''', top))

    def test_reader_plays_in_place_only_on_request(self):
        self.seed_library()
        self.open_youtube_library()
        self.scroll_to_end()
        self.click('阅读逐字稿：归档版本 23')
        self.wait_text('00:00:01.250')
        # Keep this isolated test offline, including when the real iframe is mounted.
        self.assertTrue(self._js('''
            const policy = document.createElement('meta');
            policy.httpEquiv = 'Content-Security-Policy';
            policy.content = "frame-src 'none'";
            document.head.append(policy);
            const poster = document.querySelector('.reading .source + .player .poster');
            const source = getComputedStyle(document.querySelector('.reading .source'));
            return !document.querySelector('.youtube-playback iframe') && !!poster &&
                source.borderTopWidth === '0px' && source.color === 'rgb(32, 79, 131)' &&
                getComputedStyle(document.querySelector('.reading h2')).fontSize === '19px' &&
                poster.querySelector('.cover').offsetWidth === poster.offsetWidth &&
                Math.abs(poster.offsetHeight - poster.offsetWidth * 9 / 16) < 2 &&
                poster.offsetWidth === document.querySelector('.transcript').offsetWidth;
        '''))
        self.screenshot('reader-before-play')
        for control, start in [('播放视频', '0'), ('00:00:01.250', '1')]:
            self.click(control)
            self._wait('按指定位置播放', lambda: self._js('''
                const frame = document.querySelector('.youtube-playback:not(.floating) iframe');
                if (!frame) return false;
                const url = new URL(frame.src);
                const id = new URL(document.querySelector('.reading .source').innerText.split(' ')[0]).searchParams.get('v');
                return url.origin === 'https://www.youtube.com' && url.pathname === '/embed/' + id &&
                    url.searchParams.get('autoplay') === '1' && url.searchParams.get('start') === arguments[0];
            ''', start))
            self.click_prefix('全部文章')
            self._wait('离开视频页后默认出现小窗', lambda: self._js('''
                return !!document.querySelector('.youtube-playback.floating iframe');
            '''))
            self.click('关闭视频小窗')
            self.assertIsNone(self._js("return document.querySelector('.youtube-playback iframe')"))
            self.open_youtube_library()
            self.scroll_to_end()
            self.click('阅读逐字稿：归档版本 23')

    def _install_playable_frame(self):
        # 模拟嵌入页，不访问 YouTube。用 WebKit 实际播放带静音音轨的样片，检查媒体状态未重置。
        sample = subprocess.check_output([
            'ffmpeg', '-nostdin', '-loglevel', 'error', '-filter_threads', '1',
            '-f', 'lavfi', '-i', 'testsrc2=s=96x54:r=10:d=18',
            '-f', 'lavfi', '-i', 'anullsrc=r=44100:cl=mono:d=18',
            '-c:v', 'libvpx', '-c:a', 'libvorbis', '-threads', '1', '-f', 'webm', '-'
        ], timeout=20)
        self._js('''
            const srcdoc = `<body style="margin:0;background:#111"><video controls playsinline preload="auto"
              style="display:block;width:100vw;height:100vh" src="data:video/webm;base64,${arguments[0]}"></video></body>`;
            const policy = document.createElement('meta');
            policy.httpEquiv = 'Content-Security-Policy';
            policy.content = "frame-src 'self'";
            document.head.append(policy);
            window.playerLoads = 0;
            window.playerCommands = [];
            new MutationObserver(() => {
              const frame = document.querySelector('.youtube-playback iframe');
              if (!frame || frame.hasAttribute('srcdoc')) return;
              frame.addEventListener('load', () => {
                const child = frame.contentWindow;
                const video = frame.contentDocument?.querySelector('video');
                if (!video) return;
                window.playerLoads++;
                child.postMessage = (data, origin) => {
                  const message = JSON.parse(data);
                  if (message.event === 'listening') {
                    if (origin !== 'https://www.youtube.com') throw Error('指定 YouTube 源');
                    queueMicrotask(() => window.dispatchEvent(new MessageEvent('message', {
                      origin, source: child, data: JSON.stringify({ id: message.id, event: 'onReady' }),
                    })));
                  } else {
                    window.playerCommands.push([message.func, message.args]);
                    if (message.func === 'seekTo') video.currentTime = message.args[0];
                    if (message.func === 'playVideo') void video.play();
                  }
                };
              }, {capture: true});
              frame.srcdoc = srcdoc;
            }).observe(document.querySelector('#app'), {childList: true, subtree: true});
        ''', base64.b64encode(sample).decode())

    def test_same_playing_frame_survives_navigation_and_restores(self):
        def press_by_keyboard(label):
            button = self._wait(label, lambda: self._find(label, 'button', True))
            element = button['element-6066-11e4-a52e-4f735466cecf']
            self._call(f'/element/{element}/value', {'text': '\ue007'})

        self.resize_window(1100, 750)
        self.seed_library()
        self._install_playable_frame()
        self.open_youtube_library()
        self.scroll_to_end()
        self.click('阅读逐字稿：归档版本 23')
        self.click('播放视频')
        self._wait('嵌入测试媒体已解码', lambda: self._js('''
            const frame = document.querySelector('.youtube-playback iframe');
            const video = frame?.contentDocument?.querySelector('video');
            if (!video || video.readyState < 2 || !window.playerLoads) return false;
            window.originalFrame = frame;
            window.originalVideo = video;
            const track = video.addTextTrack('captions', '测试字幕', 'zh');
            track.addCue(new VTTCue(0, 17, '字幕状态演示'));
            track.mode = 'showing';
            void video.play();
            return true;
        '''))
        start = self._wait('媒体正在播放', lambda: self._js('''
            return !originalVideo.paused && originalVideo.currentTime > 0.15 && originalVideo.currentTime;
        '''))
        self._js('originalVideo.playbackRate = 1.25;')
        self._wait('内嵌播放器与封面槽同位置', lambda: self._js('''
            const area = document.querySelector('.player-area').getBoundingClientRect();
            const frame = originalFrame.getBoundingClientRect();
            return ['x','y','width','height'].every(k => Math.abs(area[k] - frame[k]) < 1);
        '''))
        self._js("""
            const youtube = [...document.querySelectorAll('aside nav > details')]
                .find(d => d.firstElementChild.textContent.trim() === 'YouTube');
            [...youtube.querySelectorAll('details.branch')].at(-1).open = true;
        """)
        self.click_prefix('互动作业')
        self._wait('换博主后媒体未加载第二次且进度递增', lambda: self._js('''
            return !!originalFrame.closest('.floating') && !originalVideo.paused &&
                originalVideo.currentTime > arguments[0] + 0.15 && playerLoads === 1;
        ''', start))
        self.click('阅读逐字稿：互动回归样本')
        self.wait_text('无时间戳原文。')
        self.assertTrue(self._js('return originalFrame.isConnected && playerLoads === 1'))
        self._js('originalVideo.pause()')
        paused = self._js('return originalVideo.currentTime')
        for page in ('关注管理', '采集任务', '接口服务', '系统设置', '全部文章'):
            self.click_prefix(page)
            same, is_paused, current, rate, captions, loads = self._js('''
                const current = document.querySelector('.youtube-playback.floating iframe');
                return [current === originalFrame && current.contentDocument.querySelector('video') === originalVideo,
                    originalVideo.paused, originalVideo.currentTime,
                    originalVideo.playbackRate, originalVideo.textTracks[0].mode, playerLoads];
            ''')
            self.assertEqual((same, is_paused, rate, captions, loads), (True, True, 1.25, 'showing', 1), page)
            self.assertAlmostEqual(current, paused, delta=0.05, msg=page)
        self.assertTrue(self._js('''
            const b = document.querySelector('.floating.youtube-playback').getBoundingClientRect();
            return b.width === 360 && Math.round(b.height) === 203 &&
                innerWidth - b.right === 16 && innerHeight - b.bottom === 16;
        '''))
        self.click_prefix('系统设置')
        self.wait_text(FLOAT_LABEL)
        hover_x, hover_y = self._js('''
            const b = document.querySelector('.youtube-playback').getBoundingClientRect();
            return [Math.round(b.left + b.width / 2), Math.round(b.top + 14)];
        ''')
        self._call('/actions', {'actions': [{
            'type': 'pointer', 'id': 'mouse', 'parameters': {'pointerType': 'mouse'},
            'actions': [{'type': 'pointerMove', 'x': hover_x, 'y': hover_y, 'duration': 0}],
        }]})
        self._wait('小窗悬停显示控制', lambda: self._js('''
            return getComputedStyle(document.querySelector('.youtube-playback .actions')).opacity === '1';
        '''))
        self.screenshot('floating-video')
        handle = self._js('return document.querySelector(".youtube-playback .move-handle")')
        x = self._js('return Math.round(arguments[0].getBoundingClientRect().left + 22)', handle)
        self.drag_horizontal(handle, [x - 35, x - 105])
        self._wait('小窗被拖动', lambda: self._js('''
            const b = document.querySelector('.floating.youtube-playback').getBoundingClientRect();
            return Math.abs(innerWidth - b.right - 121) < 2 && b.width === 360;
        '''))
        corner = self._js('return document.querySelector(".youtube-playback .resize-handle.nw")')
        x = self._js('return Math.round(arguments[0].getBoundingClientRect().left + 6)', corner)
        self.drag_horizontal(corner, [x - 28, x - 80])
        self._wait('从边角等比放大', lambda: self._js('''
            const b = document.querySelector('.floating.youtube-playback').getBoundingClientRect();
            return b.width > 410 && Math.abs(b.width * 9 / 16 - b.height) < 0.1 &&
                Math.abs(innerWidth - b.right - 121) < 2;
        '''))
        self.click('还原到原视频详情')
        self.wait_text('00:00:01.250')
        self.assertTrue(self._js('''
            return document.querySelector('.reading h2').innerText === '归档版本 23' &&
                document.querySelector('aside button[title="仓库样例"]').ariaPressed === 'true' &&
                originalFrame === document.querySelector('.youtube-playback:not(.floating) iframe') &&
                playerLoads === 1 && originalVideo.paused && Math.abs(originalVideo.currentTime - arguments[0]) < 0.05;
        ''', paused))
        self.click('00:00:01.250')
        self._wait('同一视频上的时间戳执行跳转和继续播放、不重新加载', lambda: self._js('''
            return JSON.stringify(playerCommands) === JSON.stringify([['seekTo',[1,true]],['playVideo',[]]]) &&
                !originalVideo.paused && originalVideo.currentTime >= 1 && playerLoads === 1;
        '''))
        self.click('← 返回视频')
        press_by_keyboard('阅读逐字稿：归档版本 23')
        self._wait('自行返回原详情会自动内嵌', lambda: self._js('''
            return originalFrame === document.querySelector('.youtube-playback:not(.floating) iframe') &&
                playerLoads === 1;
        '''))
        self.click('← 返回视频')
        press_by_keyboard('阅读逐字稿：归档版本 22')
        press_by_keyboard('00:00:01.250')
        self._wait('主动播放第二个视频才替换播放器', lambda: self._js('''
            const frames = document.querySelectorAll('.youtube-playback iframe');
            return frames.length === 1 && !originalFrame.isConnected && playerLoads === 2 &&
                new URL(frames[0].src).pathname.endsWith('/video000022') &&
                new URL(frames[0].src).searchParams.get('start') === '1';
        '''))
        self._wait('第二个视频已加载', lambda: self._js('''
            const video = document.querySelector('.youtube-playback iframe').contentDocument.querySelector('video');
            if (!Number.isFinite(video.duration)) return false;
            video.currentTime = video.duration - 0.2;
            video.muted = true;
            void video.play();
            return true;
        '''))
        self._wait('自然播放结束', lambda: self._js('''
            return document.querySelector('.youtube-playback iframe').contentDocument.querySelector('video').ended;
        '''))
        self._js("void document.querySelector('.youtube-playback iframe').contentDocument.querySelector('video').play()")
        self._wait('结束后同一播放器可重播', lambda: self._js('''
            const video = document.querySelector('.youtube-playback iframe').contentDocument.querySelector('video');
            return playerLoads === 2 && !video.paused && video.currentTime < 2;
        '''))
        self.click_prefix('全部文章')
        self.click('关闭视频小窗')
        self.assertIsNone(self._js('return document.querySelector(".youtube-playback iframe")'))

    def test_float_switch_saves_and_leaving_stops_when_disabled(self):
        self.seed_library()
        self.click_prefix('系统设置')
        switch = self._wait(FLOAT_LABEL, lambda: self._find(FLOAT_LABEL, '[role=switch]', True))
        self.assertEqual(self._js('''
            const toggle = arguments[0];
            return [toggle.ariaChecked, toggle.closest('.row').previousElementSibling.querySelector('h3').innerText];
        ''', switch), ['true', '关闭窗口时最小化到托盘'])
        with self.observe('update_window_settings') as saved:
            self.click(FLOAT_LABEL)
        self.assertEqual(saved.data, {'closeToTray': False, 'floatYoutubePlayback': False})
        data, = self.home.glob('.tmp*/window.json')
        self.assertEqual(json.loads(data.read_text()), saved.data)
        self._js('location.reload()')
        self.click_prefix('系统设置')
        switch = self._wait(FLOAT_LABEL, lambda: self._find(FLOAT_LABEL, '[role=switch]', True))
        self.assertEqual(self._js('return arguments[0].ariaChecked', switch), 'false')
        self._js('''
            const policy = document.createElement('meta');
            policy.httpEquiv = 'Content-Security-Policy';
            policy.content = "frame-src 'none'";
            document.head.append(policy);
        ''')
        self.open_youtube_library()
        self.scroll_to_end()
        self.click('阅读逐字稿：归档版本 23')
        self.click('播放视频')
        self.assertIsNotNone(self._js('return document.querySelector(".youtube-playback:not(.floating) iframe")'))
        self.click_prefix('关注管理')
        self.assertIsNone(self._js('return document.querySelector(".youtube-playback iframe")'))
        self.open_youtube_library()
        self.scroll_to_end()
        self.click('阅读逐字稿：归档版本 23')
        self._wait('重新打开详情仍为封面', lambda: self._find('播放视频', 'button', True))

    def test_metrics_history_and_failed_explicit_actions_keep_archive(self):
        self.seed_library()
        self.open_youtube_library()
        self.scroll_to_end()
        self.click('阅读逐字稿：互动回归样本')
        self.wait_text('无时间戳原文。', '数据更新于：', '暂无封面')
        self.assertEqual(self._js('''
            const summary = document.querySelector('.reading summary');
            const value = getComputedStyle(summary.querySelector('span span'));
            return [value.fontSize, value.fontWeight, value.color, getComputedStyle(summary, '::after').content];
        '''), ['12px', '400', 'rgb(99, 113, 132)', 'none'])
        self.assertIsNone(self._js("return document.querySelector('.transcript time')"))
        self.assertIsNone(self._js("return document.querySelector('.reading .duration')"))
        rows = "return [...document.querySelectorAll('.reading details[open] [aria-label=\"YouTube 互动历史\"] tbody tr')].map(r => [...r.cells].slice(1).map(td => td.innerText));"
        self.assertFalse(self._js("return document.querySelector('.reading details').open"))
        self.assertEqual(self._js(rows), [])
        self._js("document.querySelector('.reading summary').click()")
        expected = [['12', '—', '0'], ['11', '5', '7']]
        self.assertEqual(self._js(rows), expected)
        with self.observe('sync_youtube_metrics') as sync:
            self.click('同步互动')
        self.assertFalse(sync.ok, '无效视频编号不得触发在线查询')
        self.assertEqual(sync.args['id'], 'invalid')
        self.wait_text('同步互动未完成')
        self.assertEqual(self._js(rows), expected)
        with self.observe('open_youtube_source') as source:
            self.click('https://www.youtube.com/watch?v=invalid ↗')
        self.assertFalse(source.ok, '无效视频编号不得打开浏览器')
        self.assertEqual(source.args['id'], 'invalid')
        self.wait_text('无法打开原视频', '无时间戳原文。')

    def test_follow_row_uses_linked_native_channel_and_does_not_fall_back_to_all(self):
        self.resize_window(1040, 700)
        accounts = self.seed_library()
        database, = self.home.glob('.tmp*/library.sqlite')
        empty_channel = 'UC' + 'C' * 22
        with closing(sqlite3.connect(database.as_uri() + '?mode=rw', uri=True)) as db, db:
            for handle, channel in [('emptybound', empty_channel), ('beforefollow', None)]:
                accounts[handle] = db.execute('''INSERT INTO followed_accounts (platform,platform_user_id,
                    handle,handle_key,display_name,profile_url,is_following,collection_enabled)
                    VALUES ('youtube',?,?,?,?,?,1,0)''',
                    (channel, handle, handle, f'关注 {handle}', f'https://www.youtube.com/@{handle}')).lastrowid
            db.execute("UPDATE youtube_videos SET channel_handle_key='beforefollow' WHERE channel_id=?", (OTHER,))
        archived = [f'video{i:06}' for i in range(24)]
        for handle, native_id, filter_label, ids in [
            ('boxdemo', CHANNEL, '仓库样例', archived),
            ('beforefollow', OTHER, '互动作业', ['invalid']),
            ('unbound', None, '关注 unbound', []),
            ('emptybound', empty_channel, '关注 emptybound', []),
        ]:
            with self.subTest(handle=handle):
                self.click_prefix('关注管理')
                self.fill('搜索关注名单', handle)
                with self.observe('youtube_channel_id') as result:
                    self.click('视频')
                self.assertTrue(result.ok, result.error)
                self.assertEqual(result.args['accountId'], accounts[handle])
                self.assertEqual(result.data, native_id)
                self._wait('素材库选中该频道', lambda: self._js(
                    'return document.querySelector("#author .label")?.textContent') == filter_label)
                if ids:
                    self._wait('仅关联频道的归档', lambda: self.filtered_ids() == ids)
                    continue
                self.wait_text('没有匹配的视频')
                self.assertEqual(self.filtered_ids(), [])
                self.assertIsNone(self._find('返回全部视频', 'button'))
                self.assertEqual(self.value('搜索本地视频素材'), '')
                self.assertEqual(self._js('return document.querySelector("#day .label").textContent'), '全部日期')
                for label in ('最新发布', '最多观看', '最多点赞', '最多评论', '重置', '清除筛选'):
                    self.assertIsNotNone(self._find(label, 'button', True))
                if handle == 'unbound':
                    self.screenshot('empty-follow-normal-library')
                self.select_option('按频道筛选', '仓库样例')
                self._wait('可切换至其他频道', lambda: self.filtered_ids() == archived)
                self.select_option('按频道筛选', '关注 ' + handle)
                self.wait_text('没有匹配的视频')
                self.click('清除筛选')
                self._wait('清除后恢复全部素材', lambda: len(self.filtered_ids()) == 25)
                self.assertEqual(self._js('return document.querySelector("#author .label").textContent'), '全部频道')

        self.click_prefix('关注管理')
        self.fill('搜索关注名单', 'unbound')
        self.wait_text('@unbound')
        with closing(sqlite3.connect(database.as_uri() + '?mode=rw', uri=True)) as db, db:
            db.execute('UPDATE followed_accounts SET is_following=0 WHERE id=?', (accounts['unbound'],))
        with self.observe('youtube_channel_id') as rejected:
            self.click('视频')
        self.assertFalse(rejected.ok)
        self.assertEqual(rejected.error, '该账号已不在关注名单中')
        self.wait_text(rejected.error)
        self.assertNotIn('没有匹配的视频', self.page_text())
        self.assertEqual(self.filtered_ids(), [])

        self.click_prefix('关注管理')
        self.fill('搜索关注名单', 'boxdemo')
        self.click('采集')
        self.wait_text('已选 1 个频道', '定时已暂停')
        self.assertEqual(self._js('''
            return [...document.querySelectorAll('dialog[open] [aria-label="关注名单"] label')]
              .filter(label => label.querySelector('input').checked)
              .map(label => label.childNodes[1].textContent.trim() + ' ' + label.querySelector('small').innerText.trim());
        '''), ['关注 boxdemo @boxdemo'])

    def test_x_favorite_removal_toast_is_success_only_in_list_and_preview(self):
        self.resize_window(1040, 700)
        self.seed_library(favorites=True)
        database, = self.home.glob('.tmp*/library.sqlite')
        with closing(sqlite3.connect(database.as_uri() + '?mode=rw', uri=True)) as db, db:
            db.execute('''CREATE TRIGGER reject_fixture_removal BEFORE DELETE ON favorites
                WHEN OLD.article_id='7' BEGIN SELECT RAISE(ABORT, '测试拒绝取消'); END''')

        def toast():
            return self._js('''return [...document.querySelectorAll('main .toast')]
                .find(el => el.getClientRects().length)?.innerText || '';''')

        self.click_prefix('我的收藏')
        for category, command, list_labels, last, empty in [
            ('X 长文 3', 'set_favorite', ['长文收藏 7', '长文收藏 8'], '长文收藏 9', '尚未收藏文章'),
            ('X 短文 3', 'set_short_post_favorite', ['作者 7 的短文', '作者 8 的短文'], '原帖正文 9', '尚未收藏短文'),
        ]:
            self.click(category)
            list_button = '取消个人收藏：' + list_labels[0]
            if category.startswith('X 长文'):
                with self.observe(command) as failed:
                    self.click(list_button)
                self.assertFalse(failed.ok)
                self.wait_text('个人收藏未保存', '测试拒绝取消')
                self.assertFalse(toast())
                self.assertIsNotNone(self._find(list_button, 'button'))
                self.assertIsNotNone(self.favorite_total(8))
                with closing(sqlite3.connect(database.as_uri() + '?mode=rw', uri=True)) as db, db:
                    db.execute('DROP TRIGGER reject_fixture_removal')
            with self.observe(command) as row:
                self.click(list_button)
            self.assertTrue(row.ok, row.error)
            self.assertEqual(row.args, {'id': '7', 'enabled': False})
            self._wait('列表取消提示', lambda: toast() == '已取消收藏')
            self.wait_hidden(list_button)
            self.screenshot(command + '-list-cancel')
            self._wait('提示自动消失', lambda: not toast())
            self.click(last)
            with self.observe(command) as preview:
                self.click('取消个人收藏')
            self.assertTrue(preview.ok, preview.error)
            self.assertEqual(preview.args, {'id': '9', 'enabled': False})
            self._wait('预览取消提示', lambda: toast() == '已取消收藏')
            self.click('取消个人收藏：' + list_labels[1])
            self.wait_text(empty)
            self.assertEqual(toast(), '已取消收藏')
            self._wait('空列表上的提示自动消失', lambda: not toast())
        self._wait('仅剩 YouTube 收藏', lambda: self.favorite_total(2))
        self.assertIsNotNone(self._find('YouTube 2', 'button'))
        self.click_prefix('全部文章')
        self.wait_text('长文收藏 7')
        for enabled in (True, False):
            with self.observe('set_favorite') as changed:
                self._js('''document.querySelector('td[title="长文收藏 7"] .library-star').click()''')
            self.assertTrue(changed.ok, changed.error)
            self.assertEqual(changed.args, {'id': '7', 'enabled': enabled})
            self.assertFalse(toast())

    def test_favorite_counts_isolate_categories_and_cancel_preserves_archives(self):
        self.seed_library(favorites=True)
        self._wait('我的收藏初始总数为 8', lambda: self.favorite_total(8))
        self.click_prefix('我的收藏')
        self.click('X 短文 3')
        self.fill('搜索收藏内容', '引用锚点 转载者甲')
        self.wait_text('引用锚点原文', '转发者：转载者甲')
        self.assertNotIn('原帖正文 8', self.page_text())
        self.assertIsNotNone(self.favorite_total(8))
        self.assertIsNotNone(self._find('X 长文 3', 'button'))
        self.assertIsNotNone(self._find('X 短文 3', 'button'))
        self.assertIsNotNone(self._find('YouTube 2', 'button'))

        with self.observe('set_short_post_favorite') as saved:
            self.click('取消个人收藏：作者 7 的短文')
        self.assertTrue(saved.ok, saved.error)
        self.assertEqual(saved.args, {'id': '7', 'enabled': False})
        self.wait_text('没有符合条件的收藏短文。')
        self.assertIsNotNone(self.favorite_total(7))
        self.assertIsNotNone(self._find('X 长文 3', 'button'))
        self.assertIsNotNone(self._find('X 短文 2', 'button'))
        self.assertIsNotNone(self._find('YouTube 2', 'button'))
        self.click('清空筛选')
        self.wait_text('原帖正文 8', '原帖正文 9')
        self.assertNotIn('原帖正文 7', self.page_text())
        self.click('取消个人收藏：作者 8 的短文')
        self.click('取消个人收藏：作者 9 的短文')
        self.wait_text('尚未收藏短文')

        self.click('X 长文 3')
        self.assertEqual(self.value('搜索收藏内容'), '')
        self.wait_text('长文收藏 7')
        with self.observe('list_youtube_videos') as videos:
            self.click('YouTube 2')
        self.assertTrue(videos.ok, videos.error)
        self.assertIs(videos.args['query']['favoritesOnly'], True)
        favorites = ['video000022', 'video000023']
        self._wait('只列出视频收藏', lambda: self.filtered_ids() == favorites)
        self.fill('搜索收藏视频', '绝不命中的词')
        self.wait_text('没有匹配的收藏视频')
        self.assertIsNotNone(self._find('YouTube 2', 'button'))
        self.click('清除筛选')
        self._wait('清除后仍在视频收藏', lambda: self.filtered_ids() == favorites)
        self.click('阅读逐字稿：归档版本 23')
        self.wait_text('拣货员核对订单。', '原文末行。')
        with self.observe('set_youtube_favorite') as removed:
            self.click('取消收藏')
        self.assertTrue(removed.ok, removed.error)
        self.assertEqual(removed.args, {'id': 'video000023', 'enabled': False})
        self.wait_text('原文末行。')
        self.click('← 返回收藏')
        self._wait('已取消收藏的档案不在网格', lambda: self.filtered_ids() == ['video000022'])
        self._wait('我的收藏总数为 4', lambda: self.favorite_total(4))
        self._js('location.reload()')
        self._wait('重新加载后总数仍为 4', lambda: self.favorite_total(4))
        self.open_youtube_library()
        self._wait('取消收藏的视频仍在素材库', lambda: 'video000023' in self.filtered_ids())
        self.scroll_to_end()
        self.click('收藏 归档版本 23')
        self._wait('从网格重新收藏后总数为 5', lambda: self.favorite_total(5))
        self.click_prefix('我的收藏')
        self._wait('视频收藏网格重新包含该视频', lambda: self.filtered_ids() == ['video000022', 'video000023'])
