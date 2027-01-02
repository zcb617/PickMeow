"""分栏拖动、动态行高以及跨虚拟窗口的阅读操作。"""
from contextlib import closing
import sqlite3

from app import AppTest


def seed_articles(home, count):
    database, = home.glob('.tmp*/library.sqlite')
    with closing(sqlite3.connect(database.as_uri() + '?mode=rw', uri=True)) as db, db:
        db.executemany('''INSERT INTO articles(article_id, source_url, author_handle, author_name,
                title, body, content_state, published_ms, archive_root, relative_dir)
            VALUES (?, ?, '@demo', '测试作者', ?, ?, 'full', ?, ?, '归档')''', (
            (str(i), f'https://x.com/demo/status/{i}',
             f'{i:05d} 盘点和跨仓调拨的出入库单据应该如何核对',
             f'正文编号 {i:05d}' + ('，需要月末复核' if i % 10 == 0 else ''),
             1740000000000 - i * 1000, str(home)) for i in range(1, count + 1)))
        db.execute("UPDATE articles SET published_raw = strftime('%Y-%m-%dT%H:%M:%SZ', published_ms / 1000, 'unixepoch')")
        db.execute('''INSERT INTO blocks(article_id, position, kind, text_content)
                      SELECT article_id, 0, 'text', body FROM articles''')


class TestXSourceTable(AppTest):
    def _open_articles(self, count):
        self.wait_text('素材库暂无文章')
        self.resize_window(1200, 800)
        seed_articles(self.home, count)
        self._js('location.reload()')
        self.wait_text(f'{count} / {count} 篇', '正文编号 00001')
        rows = self._js('return document.querySelectorAll(".grid tbody td:first-child[title]").length')
        self.assertGreater(rows, 0)
        self.assertLess(rows, 100, '800 篇以上不应全部渲染到表格里')

    def _drag(self, *percentages):
        handle, left, width = self._js('''
            const el = document.querySelector('.splitter'), box = el.parentNode.getBoundingClientRect()
            return [el, box.left, box.width]
        ''')
        self.drag_horizontal(handle, [left + width * p / 100 for p in percentages])
        self._wait('松开后分栏宽度已保存', lambda: self._js('''
            const s = document.querySelector('.splitter')
            return Number(s.getAttribute('aria-valuenow')) === arguments[0] &&
                Math.round(Number(localStorage.getItem('library.listPercent'))) === arguments[0]
        ''', percentages[-1]))

    def _scroll_away(self):
        self._js('const g = document.querySelector(".grid"); g.scrollTop = g.scrollHeight * 0.45')
        self._wait('滚到中部，首篇已退出渲染窗口', lambda: self._js('''
            const g = document.querySelector('.grid'), box = g.getBoundingClientRect()
            return !g.querySelector('.selected') && !!document.elementFromPoint(
                box.left + 90, box.top + g.clientHeight / 2)?.closest('td[title]')
        '''))

    def test_resize_keeps_selected_row_center_and_edges(self):
        self._open_articles(800)
        self._drag(70)
        self._scroll_away()
        title = self._js('''
            const g = document.querySelector('.grid'), box = g.getBoundingClientRect()
            const row = document.elementFromPoint(box.left + 90, box.top + g.clientHeight / 2).closest('tr')
            row.click()
            return row.cells[0].title
        ''')
        self.wait_text('正文编号 ' + title[:5])
        for position in ('中间', '靠下', '靠上'):
            with self.subTest(position=position):
                # 从一行拖到两行，再在同一次按压内拖回。记录中间帧和松开后的坐标。
                self._js('''
                    const g = document.querySelector('.grid'), s = document.querySelector('.splitter')
                    const row = g.querySelector('.selected'), preview = document.querySelector('.reader article')
                    const top = g.querySelector('th').getBoundingClientRect().bottom
                    const bottom = g.getBoundingClientRect().top + g.clientHeight
                    const r = row.getBoundingClientRect()
                    const center = arguments[0] === '中间' ? (top + bottom) / 2 :
                        arguments[0] === '靠下' ? bottom - r.height / 2 - 2 : top + r.height / 2 + 2
                    g.scrollTop += Math.round((r.top + r.bottom) / 2 - center)
                    window.dragFrames = []
                    let released = false
                    function sample() {
                        const b = row.getBoundingClientRect()
                        const alive = preview.isConnected && row.isConnected && row.classList.contains('selected')
                        dragFrames.push([g.clientWidth, b.height, (b.top + b.bottom) / 2, top,
                            g.getBoundingClientRect().top + g.clientHeight, alive, released])
                        if (!released || !dragFrames.at(-2)?.[6]) requestAnimationFrame(sample)
                    }
                    s.addEventListener('pointerdown', sample, {once: true})
                    s.addEventListener('pointerup', () => { released = true }, {once: true})
                ''', position)
                self._drag(62, 48, 38, 30, 34, 46, 55, 70)
                frames = self._wait('松手后的排版稳定', lambda: self._js(
                    'return dragFrames.at(-2)?.[6] && dragFrames'))
                original = frames[0][2]
                self.assertGreater(max(f[1] for f in frames if not f[6]), frames[0][1], '未触发换行')
                self.assertEqual(frames[0][0:2], frames[-1][0:2])
                for width, height, actual, top, bottom, alive, released in frames:
                    self.assertTrue(alive, '不应回收选中行或重建文章预览')
                    expected = max(top + height / 2, min(original, bottom - height / 2))
                    self.assertAlmostEqual(actual, expected, delta=1, msg=f'宽度 {width}，已松开 {released}')

    def test_offscreen_selection_does_not_pull_back_but_keyboard_reveals(self):
        self._open_articles(5000)
        self._drag(70)
        self._scroll_away()
        first = '''
            const g = document.querySelector('.grid'), y = g.querySelector('th').getBoundingClientRect().bottom
            const row = document.elementFromPoint(g.getBoundingClientRect().left + 90, y + 1).closest('tr')
            return [row.cells[0].title, row.getBoundingClientRect().top - y]
        '''
        _, offset = self._js(first)
        self._js('document.querySelector(".grid").scrollTop += arguments[0] + 7', offset)
        title, offset = self._js(first)
        self._drag(55, 40, 30)
        after, clipped = self._js(first)
        self.assertEqual(after, title)
        self.assertAlmostEqual(clipped, offset, delta=1)
        self.assertFalse(self._js('return !!document.querySelector(".grid .selected")'))
        self.wait_text('正文编号 00001')
        self._js('window.dispatchEvent(new KeyboardEvent("keydown", {key:"ArrowDown"}))')
        self.wait_text('正文编号 00002')
        self._wait('第二篇显示在表头下', lambda: self._js('''
            const row = document.querySelector('.grid .selected')
            return row?.cells[0].title.startsWith('00002 ') &&
                row.getBoundingClientRect().top >= document.querySelector('.grid th').getBoundingClientRect().bottom - 1
        '''))
        self._js('document.querySelector(".splitter").dispatchEvent(new MouseEvent("dblclick"))')
        self._wait('双击恢复 45%', lambda: self._js('return localStorage.getItem("library.listPercent") === "45"'))
        self._js('document.querySelector(".splitter").dispatchEvent(new KeyboardEvent("keydown", {key:"ArrowRight"}))')
        self._js('location.reload()')
        self._wait('重新打开记住键盘调整的比例', lambda: self._js('''
            return document.querySelector('.splitter')?.getAttribute('aria-valuenow') === '47'
        '''))

    def test_search_sort_favorite_and_return_from_expanded_reader(self):
        self._open_articles(800)
        self.fill('搜索本地素材', '月末复核')
        self.wait_text('80 / 800 篇', '正文编号 00010')
        self.assertEqual(self._js('return document.querySelector(".grid .snippet mark").textContent'), '月末复核')
        self._drag(70)  # 宽度足够，发布时间列不再被横向滚动区裁掉。
        self._scroll_away()
        self.click_prefix('发布时间')
        self.wait_text('正文编号 00800')
        self.assertEqual(self._js('return document.querySelector(".grid").scrollTop'), 0)
        self.click('仅列表')
        self._wait('预览收起', lambda: self._js('return !document.querySelector(".reader")'))
        self.click('显示预览')
        self._wait('预览正文可见', lambda: self._js('''
            const article = document.querySelector('.reader article')
            return article?.checkVisibility({visibilityProperty: true}) &&
                article.innerText.includes('正文编号 00800')
        '''))
        # 等预览展开后的布局和尺寸通知落地，再模拟用户滚动列表。
        self._call('/execute/async', {
            'args': [],
            'script': 'requestAnimationFrame(() => requestAnimationFrame(() => arguments[0](true)))',
        })
        self._scroll_away()
        selected = self._js('''
            const g = document.querySelector('.grid'), r = g.getBoundingClientRect()
            const row = document.elementFromPoint(r.left + 80, r.top + g.clientHeight / 2).closest('tr')
            row.click()
            return row.cells[0].title.slice(0, 5)
        ''')
        self.wait_text('正文编号 ' + selected)
        with self.observe('set_favorite') as saved:
            self._js('document.querySelector(".grid .selected button").click()')
        self.assertTrue(saved.ok, saved.error)
        self.assertEqual(saved.args['id'], str(int(selected)))
        before = self._js('''
            const row = document.querySelector('.grid .selected'), y = row.getBoundingClientRect().top
            row.dispatchEvent(new MouseEvent('dblclick', {bubbles:true}))
            return y
        ''')
        self._wait('展开阅读', lambda: self._js('return !document.querySelector(".grid").checkVisibility()'))
        self._js('window.dispatchEvent(new KeyboardEvent("keydown", {key:"Escape"}))')
        self._wait('退出展开，原文仍选中且已收藏', lambda: self._js('''
            const row = document.querySelector('.grid .selected')
            return row?.checkVisibility() && row.cells[0].title.startsWith(arguments[0]) &&
                row.querySelector('button').getAttribute('aria-pressed') === 'true'
        ''', selected))
        self.assertAlmostEqual(self._js('return document.querySelector(".grid .selected").getBoundingClientRect().top'),
                               before, delta=1)
