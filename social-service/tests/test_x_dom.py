"""Offline Chromium fixtures: python3 app/social-service/tests/test_x_dom.py (Playwright)."""
from pathlib import Path
import unittest

from playwright.sync_api import sync_playwright


X = Path(__file__).resolve().parents[1] / 'src/platforms/x'
COLUMN = (X / 'column.js').read_text()
DOM = (X / 'article/dom.js').read_text()
LAYOUT = (X / 'article/layout.js').read_text()
READ = (X / 'article/read.js').read_text()
FORMAT = (X / 'article/format.js').read_text()
READ_FORMAT = 'entry => (%s)(entry,(%s),(%s),(%s))' % (READ, DOM, LAYOUT, FORMAT)
ENTRY = {'handle': 'alice', 'detail': 'https://x.com/alice/status/123'}
META = '''<div data-testid="User-Name"><a href="/alice">Alice</a></div>
          <a href="/alice/status/123"><time datetime="2026-11-01T00:00:00Z">Nov 1</time></a>'''
TITLE = '<h1 data-testid="twitter-article-title">Same title</h1>'
IMAGE = '<div style="height:20px;background-image:url(https://pbs.twimg.com/media/photo.jpg)"></div>'
BADGE = '<div role="img" aria-label="Article"><svg width="12" height="12"></svg>Article</div>'


class XDom(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        playwright = sync_playwright().start()
        cls.addClassCleanup(playwright.stop)
        browser = playwright.chromium.launch()
        cls.addClassCleanup(browser.close)
        cls.page = browser.new_page()
        cls.page.route('**/*', lambda route: route.fulfill(content_type='text/html', body='<body></body>'))

    def render(self, content, wrapper='', column=False):
        tab = '<a href="/alice/articles" role="tab" aria-selected="true">Articles</a>' if column else ''
        self.page.goto('https://x.com/alice/articles' if column else ENTRY['detail'])
        self.page.set_content(f'''<main><div data-testid="primaryColumn">{tab}<div {wrapper}>
            <article data-testid="tweet">{META}{content}</article></div></div></main>''')

    def test_column_ignores_cards_and_reports_page_state(self):
        for content in ['', BADGE, '<div data-testid="quoteTweet">Article</div>']:
            self.render(content, column=True)
            self.assertEqual(self.page.evaluate(COLUMN, 'Alice'), {'empty': False, 'loading': False})
        self.render('<div role="progressbar">Loading</div>', column=True)
        self.assertTrue(self.page.evaluate(COLUMN, 'alice')['loading'])
        self.render('<div data-testid="emptyState">No articles</div>', column=True)
        self.assertEqual(self.page.evaluate(COLUMN, 'alice'), {'empty': True, 'loading': False})
        self.page.locator('[role=tab]').evaluate("el => el.setAttribute('aria-selected', 'false')")
        self.assertEqual(self.page.evaluate(COLUMN, 'alice'), {'waiting': True})
        self.assertIn('error', self.page.evaluate(COLUMN, 'other'))

    def test_column_rejects_errors_and_access_restrictions(self):
        for content in ['<div role="alert">Rate limit</div>',
                        '<div data-testid="loginButton">Log in</div>',
                        '<iframe title="challenge"></iframe>']:
            self.render(content, column=True)
            self.assertTrue(self.page.evaluate(COLUMN, 'alice')['blocked'])
        for content in ['<div data-testid="error-detail">Retry</div>',
                        '<div data-testid="emptyState">Something went wrong</div>',
                        '<div role="alert">Error</div>']:
            self.render(content, column=True)
            self.assertIn('error', self.page.evaluate(COLUMN, 'alice'))

    def test_only_original_metadata_can_disqualify_post(self):
        body = '<div data-testid="twitterArticleRichTextView">Public</div>'
        for marker in ['<div aria-label="Provides details about protected accounts.">Info</div>',
                       '<div data-testid="icon-lock">Lock</div>',
                       '<div data-testid="socialContext">Reposted</div>']:
            with self.subTest(marker=marker):
                self.render(TITLE + body)
                self.assertEqual(len(self.page.evaluate(DOM, ENTRY)['rows']), 1)
                self.page.locator('[data-testid=twitterArticleRichTextView]').evaluate(
                    '(el, html) => el.insertAdjacentHTML("beforeend", html)', marker)
                self.assertEqual(len(self.page.evaluate(DOM, ENTRY)['rows']), 1)
                for branch in ['quoteTweet', 'placementTracking']:
                    self.render(TITLE + body + f'<div data-testid="{branch}">{marker}</div>')
                    self.assertEqual(len(self.page.evaluate(DOM, ENTRY)['rows']), 1)
                self.render(marker + TITLE + body)
                self.assertEqual(self.page.evaluate(DOM, ENTRY)['rows'], [])
        self.render(TITLE + body, 'data-testid="placementTracking"')
        self.assertEqual(self.page.evaluate(DOM, ENTRY)['rows'], [])

    def test_paywall_requires_matching_original_without_readable_body(self):
        subscribe = '<a href="/alice/superfollows/subscribe" role="link">订阅解锁</a>'
        script = 'entry => (%s)(entry,(%s),(%s))' % (READ, DOM, LAYOUT)
        self.render(subscribe)
        self.assertEqual(self.page.evaluate(script, ENTRY), {'paywall': True})
        for other in [subscribe.replace('/alice/', '/other/'),
                      subscribe.replace('/alice/', 'https://example.com/alice/'),
                      f'<div data-testid="quoteTweet">{subscribe}</div>',
                      f'<div data-testid="placementTracking">{subscribe}</div>']:
            with self.subTest(other=other):
                self.render(other)
                self.assertEqual(self.page.evaluate(script, ENTRY), {'waiting': True})
        self.render(subscribe)
        self.page.locator('time').evaluate("el => el.parentElement.href='/alice/status/456'")
        self.assertEqual(self.page.evaluate(script, ENTRY), {'waiting': True})
        for button in [subscribe, f'<div data-testid="quoteTweet">{subscribe}</div>']:
            self.render(TITLE + f'<div data-testid="twitterArticleRichTextView">Public{button}</div>')
            self.assertTrue(self.page.evaluate(script, ENTRY)['body'].startswith('Public'))
        self.render(subscribe + TITLE + '<div data-testid="twitterArticleRichTextView">Unlocked</div>')
        self.assertEqual(self.page.evaluate(script, ENTRY)['body'], 'Unlocked')

    def test_article_format_tracks_visible_text_without_moving_media(self):
        self.render(TITLE + f'''<div data-testid="twitterArticleRichTextView">
            <h1 data-block="true">Same title</h1>
            <div data-block="true">😀<span style="font-weight:bold"><i>重点</i></span>和<a href="https://example.org/a">原文</a></div>
            <div data-testid="placementTracking"><p data-block="true">推广</p></div>
            <section data-block="true">{IMAGE}</section>
            <h2 data-block="true">步骤</h2>
            <ol><li data-block="true">一</li><li data-block="true">二</li></ol>
            <ul><li data-block="true"><del>划掉</del><code>名称</code></li></ul>
            <blockquote data-block="true">引用<a href="javascript:alert(1)">无效链接</a></blockquote>
            <section data-block="true"><div role="separator"></div></section>
            <section data-block="true"><pre><code>if a:\n    f(&quot;&lt;x&gt;&quot;)</code></pre></section>
            <section data-block="true"><table><tr><th>列</th></tr><tr><td>值</td></tr></table></section>
        </div>''')
        article = self.page.evaluate(READ_FORMAT, ENTRY)
        self.assertNotIn('推广', article['body'])
        before, image, after = article['blocks']
        self.assertEqual(image, {'type': 'image', 'url': 'https://pbs.twimg.com/media/photo.jpg'})
        self.assertEqual([s['kind'] for s in before['format']], ['heading1', 'paragraph'])
        self.assertEqual(before['format'][1]['runs'], [
            {'text': '😀'}, {'text': '重点', 'bold': True, 'italic': True}, {'text': '和'},
            {'text': '原文', 'link': 'https://example.org/a'}])
        lines = after['format']
        self.assertEqual([s['kind'] for s in lines], [
            'heading2', 'ordered', 'ordered', 'unordered', 'quote', 'divider', 'code', 'tableHeader', 'tableRow'])
        self.assertEqual(lines[3]['runs'], [{'text': '划掉', 'strike': True}, {'text': '名称', 'code': True}])
        self.assertIsNone(lines[4]['runs'][-1].get('link'))
        self.assertEqual(lines[6]['runs'], [{'text': 'if a:\n    f("<x>")'}])
        self.assertEqual(lines[-1]['runs'], [{'text': '值'}])

    def test_format_preserves_nested_breaks_and_ignores_ad_only_blocks(self):
        self.render(TITLE + '''<div data-testid="twitterArticleRichTextView">
            <blockquote data-block="true"><p>do</p><p><strong>not</strong></p></blockquote>
            </div>''')
        block, = self.page.evaluate(READ_FORMAT, ENTRY)['blocks']
        line, = block['format']
        self.assertEqual(''.join(r['text'] for r in line['runs']), block['text'])
        self.assertRegex(block['text'], r'do\n+not')
        self.assertTrue(line['runs'][-1]['bold'])
        self.render(TITLE + '''<div data-testid="twitterArticleRichTextView">
            <h2>步骤</h2><div data-testid="placementTracking"><div data-block="true">广告内容</div></div>
            <p>甲<br>乙</p></div>''')
        block, = self.page.evaluate(READ_FORMAT, ENTRY)['blocks']
        self.assertEqual([s['kind'] for s in block['format']], ['heading2', 'paragraph'])
        self.assertEqual(''.join(r['text'] for r in block['format'][1]['runs']), '甲\n乙')

    def test_unknown_text_falls_back_only_until_next_image(self):
        self.render(TITLE + f'''<div data-testid="twitterArticleRichTextView">
            未识别文字<h2 data-block="true">同名段落</h2>{IMAGE}
            <blockquote data-block="true">同名段落</blockquote></div>''')
        before, _, after = self.page.evaluate(READ_FORMAT, ENTRY)['blocks']
        self.assertNotIn('format', before)
        self.assertIn('未识别文字', before['text'])
        self.assertEqual(after['format'], [{'kind': 'quote', 'runs': [{'text': '同名段落'}]}])

    def test_title_and_first_image_share_the_same_text_boundary(self):
        for embedded, first_line in [(False, 'Same title'), (True, 'Same title'), (True, '')]:
            with self.subTest(embedded=embedded, first_line=first_line):
                self.render(f'''{'' if embedded else TITLE}<div data-testid="twitterArticleRichTextView">
                    {TITLE if embedded else ''}{first_line}{IMAGE}Same title follows</div>''')
                result = self.page.evaluate('''entry => {
                    const dom=(%s), layout=(%s);
                    return layout(dom({...entry,scope:true}),dom(entry).rows[0]);
                }''' % (DOM, LAYOUT), ENTRY)
                self.assertEqual(result['errors'], [])
                before = [{'type': 'text', 'text': first_line}] if first_line else []
                self.assertEqual(result['parts'], before + [
                    {'type': 'image', 'url': 'https://pbs.twimg.com/media/photo.jpg'},
                    {'type': 'text', 'text': 'Same title follows'}])

    def test_empty_body_article_requires_explicit_opt_in_and_keeps_cover(self):
        cover = '<div data-testid="article-cover-image">' + IMAGE + '</div>'
        for body_html in ['', '<div data-testid="twitterArticleRichTextView"></div>']:
            with self.subTest(body_html=body_html):
                self.render(f'<div data-testid="twitterArticleReadView">{cover}{TITLE}{body_html}</div>')
                self.assertEqual(self.page.evaluate(READ_FORMAT, ENTRY), {'waiting': True})
                article = self.page.evaluate(READ_FORMAT, {**ENTRY, 'allowEmptyBody': True})
                self.assertEqual(article['title'], 'Same title')
                self.assertEqual(article['body'], '')
                self.assertEqual(article['blocks'], [])
                self.assertEqual(article['cover'], 'https://pbs.twimg.com/media/photo.jpg')
                self.assertTrue(article['complete'])


if __name__ == '__main__':
    unittest.main()
