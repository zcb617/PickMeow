"""Read a synthetic local short-post archive through the real desktop media commands."""
import base64
from contextlib import closing
import json
import sqlite3
import subprocess

from app import AppTest

PIXEL = 'R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7'


def seed_archive(home):
    database, = home.glob('.tmp*/library.sqlite')

    def post(id, text, published, likes):
        return {
            'id': id, 'url': f'https://x.com/demo/status/{id}', 'text': text,
            'published_ms': published, 'author': {'name': '推文作者', 'handle': 'demo'},
            'media': [], 'metrics': {'likes': likes}, 'quote': None,
        }

    first = post('7', '第一段\n\n第二段\n第三行\n第四行\n第五行\n第六行\n末段全文', 1740000000000, 8)
    first['media'] = [
        {'kind': 'photo', 'url': 'https://pbs.twimg.com/media/photo.jpg'},
        {'kind': 'video', 'url': 'https://video.twimg.com/tweet_video/video.webm',
         'thumbnail_url': 'https://pbs.twimg.com/tweet_video_thumb/poster.jpg'},
    ]
    first['quote'] = post('99', '引用笔记\n第一行\n第二行\n第三行\n引用完整末段', 1730000000000, 0)
    first['quote']['media'] = [{'kind': 'photo', 'url': 'https://unavailable.invalid/media/quote.jpg'}]
    second = post('8', '最新短文', 1750000000000, 3)
    with closing(sqlite3.connect(database.as_uri() + '?mode=rw', uri=True)) as db, db:
        db.execute('''INSERT INTO articles (article_id,source_url,author_handle,author_name,title,
                    body,content_state,archive_root,relative_dir) VALUES ('7','https://x.com/demo/status/7',
                    '@demo','长文作者','长文标题','长文正文内容','full',?,'归档')''', (str(home),))
        db.execute("INSERT INTO blocks (article_id,position,kind,text_content) VALUES ('7',0,'text','长文正文内容')")
        db.executemany('INSERT INTO short_posts (post_id,payload) VALUES (?,?)', [
            (item['id'], json.dumps(item, ensure_ascii=False)) for item in (first, second)])


def seed_local_media(home, sample):
    database, = home.glob('.tmp*/library.sqlite')
    folder = database.parent / '采集数据' / 'X短文' / '7'
    folder.mkdir(parents=True)
    for filename in ['media-photo.gif', 'media-cover.gif']:
        (folder / filename).write_bytes(base64.b64decode(PIXEL))
    sample.rename(folder / 'media-video.webm')
    with closing(sqlite3.connect(database.as_uri() + '?mode=rw', uri=True)) as db, db:
        data = json.loads(db.execute("SELECT payload FROM short_posts WHERE post_id='7'").fetchone()[0])
        photo, movie = data['media']
        data['local_media'] = {
            photo['url'] + '?name=orig': 'media-photo.gif',
            movie['url']: 'media-video.webm',
            movie['thumbnail_url']: 'media-cover.gif',
        }
        db.execute("UPDATE short_posts SET payload=? WHERE post_id='7'", [json.dumps(data)])


class TestShortPostLibrary(AppTest):
    def test_comments_follow_the_selected_article_or_short_post(self):
        seed_archive(self.home)
        database, = self.home.glob('.tmp*/library.sqlite')
        with closing(sqlite3.connect(database.as_uri() + '?mode=rw', uri=True)) as db, db:
            db.execute("INSERT INTO x_reply_scans(root_id) VALUES('7')")
            reply = {'id': '77', 'url': 'https://x.com/reader/status/77', 'text': '本地评论正文',
                     'published_ms': 1740000001000, 'author': {'name': '读者', 'handle': 'reader'},
                     'media': [], 'metrics': {}, 'replying_to': {'handle': 'demo', 'post_id': '7'}}
            db.execute("INSERT INTO x_replies VALUES('7','77','7',?)", (json.dumps(reply),))
        self._js('location.reload()')
        self.wait_text('长文正文内容', '本地评论正文', '@reader', '回复 @demo')
        self.click('短文')
        self.wait_text('最新短文', '尚未采集评论')
        self.assertFalse(self._js("return document.body.innerText.includes('本地评论正文')"))
        self.fill('搜索本地素材', '第二段 引用笔记')
        self.wait_text('末段全文', '已保存 1 条', '本地评论正文', '@reader')

    def test_short_post_virtual_scroll_and_restore_media(self):
        seed_archive(self.home)
        database, = self.home.glob('.tmp*/library.sqlite')
        folder = database.parent / '采集数据' / 'X短文' / '7'
        folder.mkdir(parents=True, exist_ok=True)
        (folder / 'media-photo.gif').write_bytes(base64.b64decode(PIXEL))
        with closing(sqlite3.connect(database.as_uri() + '?mode=rw', uri=True)) as db, db:
            post = json.loads(db.execute("SELECT payload FROM short_posts WHERE post_id='7'").fetchone()[0])
            post['local_media'] = {post['media'][0]['url'] + '?name=orig': 'media-photo.gif'}
            db.execute("UPDATE short_posts SET payload=? WHERE post_id='7'", [json.dumps(post)])
            for i in range(1000, 1800):
                item = dict(post, id=str(i), url=f'https://x.com/demo/status/{i}', media=[],
                            local_media={}, text=f'库存流水 {i} ' + '批次与领料记录' * (i % 12),
                            published_ms=1730000000000 - i * 1000, quote=post['quote'] if i % 2 else None)
                db.execute('INSERT INTO short_posts(post_id,payload) VALUES (?,?)', (str(i), json.dumps(item)))
        self._js('location.reload()')
        self.wait_text('长文标题')
        self.click('短文')
        self.wait_text('802 / 802 条', '最新短文')
        loaded = '''
            const image = document.querySelector('.short-grid .thumbnail img')
            return image?.naturalWidth === 1 && !!document.querySelector('.short-grid .quote-preview')
        '''
        self._wait('含引用的短文加载本地缩略图', lambda: self._js(loaded))
        self.assertLess(self._js('return document.querySelectorAll(".short-grid .short-preview").length'), 100)
        self._js('''
            const grid = document.querySelector('.short-grid')
            grid.scrollTop = grid.scrollHeight / 2
        ''')
        self._wait('媒体离开渲染窗口', lambda: self._js('''
            const grid = document.querySelector('.short-grid')
            return !grid.querySelector('.thumbnail') && grid.innerText.includes('库存流水')
        '''))
        title = self._js('''
            const grid = document.querySelector('.short-grid'), box = grid.getBoundingClientRect()
            const row = document.elementFromPoint(box.left + 75, box.top + grid.clientHeight / 2).closest('tr')
            row.click()
            return row.querySelector('.post-text').textContent
        ''')
        self._wait('短文预览与选中项一致', lambda: self._js('''
            return document.querySelector('[aria-label="推文正文"] .post-text')?.textContent === arguments[0]
        ''', title))
        splitter, left, width = self._js('''
            const el = document.querySelector('.splitter'), p = el.parentNode.getBoundingClientRect()
            return [el, p.left, p.width]
        ''')
        self.drag_horizontal(splitter, [left + width * fraction for fraction in (0.70, 0.50, 0.30)])
        self.assertTrue(self._js('''
            const grid = document.querySelector('.short-grid'), row = grid.querySelector('.selected')
            const r = row.getBoundingClientRect()
            return row.querySelector('.post-text').textContent === arguments[0] &&
                r.top >= grid.querySelector('th').getBoundingClientRect().bottom - 1 &&
                r.bottom <= grid.getBoundingClientRect().top + grid.clientHeight + 1
        ''', title))
        self._js('document.querySelector(".short-grid").scrollTop = 0')
        self._wait('返回顶部重新加载本地缩略图与引用', lambda: self._js(loaded))
        self.assertEqual(self._js('return document.querySelector(\'[aria-label="推文正文"] .post-text\').textContent'), title)

    def test_import_finishes_while_reading_posts(self):
        self.wait_text('导入归档')
        self._js('''
            window.e2eImport = () => new Promise(resolve => { window.finishImport = resolve })
        ''')
        self.click('导入归档')
        self.wait_text('选择目录…')
        self.click('短文')
        self.wait_text('素材库暂无推文')
        seed_archive(self.home)
        self._js('''
            window.finishImport({code: 200, message: '', extendData: null, data: {
                root: '测试目录', total: 1, added: 1, updated: 0, skipped: 0, failed: 0, issues: []
            }})
        ''')
        self.wait_text('导入完成', '测试目录')
        self.click('关闭')
        self.click('长文')
        self.wait_text('长文标题', '长文正文内容')

    def test_short_post_tabs_filter_and_read_archived_content(self):
        seed_archive(self.home)
        sample = self.home / 'post.webm'
        subprocess.run([
            'ffmpeg', '-loglevel', 'error', '-nostdin', '-f', 'lavfi', '-i',
            'testsrc2=s=160x90:r=10:d=4', '-c:v', 'libvpx', '-threads', '2', str(sample),
        ], check=True, timeout=15)
        seed_local_media(self.home, sample)
        self._js('location.reload()')
        self.wait_text('长文标题', '长文正文内容')
        self._js('window.shortMediaCalls = []')
        self.assertEqual(self._js('''
            return [...document.querySelectorAll('[aria-label="素材类型"] [role=tab]')]
              .map(tab => [tab.textContent.trim(), tab.getAttribute('aria-selected')]);
        '''), [['长文', 'true'], ['短文', 'false']])
        self._wait('左侧长短文数量', lambda: self._js('''
            return document.querySelector('nav .node span')?.textContent === '1 | 2';
        '''))
        directory = self._js('''
            document.querySelectorAll('nav .branch').forEach(branch => branch.open = true);
            return document.querySelector('nav').innerText;
        ''')
        self.assertIn('全部文章', directory)
        self.assertIn('长文作者', directory)
        self.assertEqual(self._js('''
            return [...document.querySelectorAll('nav .branch .node span:last-child')]
              .map(node => node.textContent);
        '''), ['1 | 0', '1 | 2'])
        self.fill('搜索本地素材', '第二段 引用笔记')
        self.click('短文')
        self.wait_text('末段全文', '引用完整末段', '图片不可用')
        self.assertEqual(self._js("return document.querySelector('nav').innerText"), directory)
        self.assertEqual(self.value('搜索本地素材'), '第二段 引用笔记')
        self.assertEqual(self._js('''
            const list = document.querySelector('[aria-label="推文列表"]');
            const text = list.querySelector('.post-text');
            const quote = list.querySelector('.quote-text');
            const reader = document.querySelector('[aria-label="推文预览"]');
            return [list.querySelectorAll('tbody tr').length, getComputedStyle(text).webkitLineClamp,
              getComputedStyle(text).whiteSpace, getComputedStyle(quote).webkitLineClamp,
              reader.querySelector('.post-text').textContent, list.querySelectorAll('.thumbnail').length,
              !!list.querySelector('.play-mark'), shortMediaCalls.some(m => m.position === 1 && !m.preview)];
        '''), [1, '5', 'pre-wrap', '2', '第一段\n\n第二段\n第三行\n第四行\n第五行\n第六行\n末段全文', 2, True, False])
        self._wait('本地配图与视频封面', lambda: self._js('''
            const images = document.querySelectorAll('[aria-label="媒体缩略图"] img, .video-preview img');
            return images.length === 3 && [...images].every(img => img.naturalWidth > 0);
        '''))
        self.click('放大配图')
        self._wait('推文大图已打开', lambda: self._js('''
            return document.querySelector('dialog[open][aria-label="推文大图"] img')?.naturalWidth > 0;
        '''))
        self.click('关闭')
        self.click_prefix('▶ 播放视频')
        self._wait('推文视频开始播放', lambda: self._js('''
            const v = document.querySelector('[aria-label="推文视频"]');
            return v && !v.paused && v.currentTime > 0.1;
        '''))
        self._js('window.shortVideo = document.querySelector("[aria-label=推文视频]")')
        self.fill('搜索本地素材', '')
        self.wait_text('最新短文')
        self.click_prefix('点赞')
        self._js('''
            document.querySelector('[aria-label="推文列表"] tbody tr').dispatchEvent(new MouseEvent('dblclick', {bubbles:true}));
        ''')
        self.assertTrue(self._js('''
            return document.querySelector('[aria-label="推文列表"]').checkVisibility() &&
              document.querySelector('[aria-label="推文正文"]').innerText.includes('末段全文');
        '''))
        self.click('长文')
        self.wait_text('长文标题', '长文正文内容')
        self.assertTrue(self._js('return shortVideo.paused && !shortVideo.isConnected'))
        self.click('短文')
        self.wait_text('末段全文')  # The shared likes sort is still active.
        self.click('仅列表')
        self.assertFalse(self._js('return !!document.querySelector("[aria-label=推文预览]")'))
        self._js('''
            const [row, next] = document.querySelectorAll('[aria-label="推文列表"] tbody tr');
            if (!row.innerText.includes('第一段')) throw Error('共享排序未保留');
            next.click();
        ''')
        self._wait('点击行切换右侧正文', lambda: self._js('''
            return document.querySelector('[aria-label="推文正文"] .post-text')?.textContent === '最新短文';
        '''))
