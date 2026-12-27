from app import AppTest, DESKTOP


class TestArticleLayout(AppTest):
    def test_a_mixed_atomic_block_preserves_media_order_and_replaces_only_players(self):
        layout = (DESKTOP.parent / 'social-service/src/platforms/x/article/layout.js').read_text()
        result = self._js('''
            const url = 'https://x.com/synthetic/status/123';
            const container = document.createElement('div');
            container.innerHTML = `
                <p>前文</p>
                <div data-block="true" data-offset-key="mixed-0-0">
                    <div data-testid="videoComponent">
                        <img width="20" height="20" id="poster">
                        <video width="20" height="20"></video>
                    </div>
                    <img width="20" height="20" id="photo">
                    <div data-testid="videoPlayer"><video width="20" height="20"></video></div>
                </div>
                <p>后文</p>`;
            document.body.append(container);
            const body = '前文\\n后文';
            const photo = container.querySelector('#photo');
            const poster = container.querySelector('#poster');
            const scope = {url, body, bodyEl: container, media: [], quotes: [], pictures: [
                {e: poster, url: 'https://pbs.twimg.com/ext_tw_video_thumb/poster.jpg'},
                {e: photo, url: 'https://pbs.twimg.com/media/fixture.jpg?name=orig'},
            ]};
            const layout = ((location) => (\n        ''' + layout + '''
            ))(new URL(url));
            try {
                const between = layout(scope, {url, body}, [['mixed', 2]]);
                photo.parentElement.prepend(photo);
                const before = layout(scope, {url, body}, [['mixed', 2]]);
                return {between, before};
            }
            finally { container.remove(); }
        ''')
        before_text = {'type': 'text', 'text': '前文'}
        after_text = {'type': 'text', 'text': '后文'}
        first = {'type': 'video', 'videoSlot': ['mixed', 0]}
        second = {'type': 'video', 'videoSlot': ['mixed', 1]}
        photo = {'type': 'image', 'url': 'https://pbs.twimg.com/media/fixture.jpg?name=orig'}
        self.assertEqual(result, {
            'between': {'errors': [], 'parts': [before_text, first, photo, second, after_text]},
            'before': {'errors': [], 'parts': [before_text, photo, first, second, after_text]},
        })

    def test_direct_video_address_remains_available_without_article_response(self):
        layout = (DESKTOP.parent / 'social-service/src/platforms/x/article/layout.js').read_text()
        result = self._js('''
            const url = 'https://x.com/synthetic/status/123';
            const container = document.createElement('div');
            container.innerHTML = `<p>开头</p>
                <video controls preload="none" width="20" height="20"
                  src="https://video.twimg.com/fixture/first.mp4?tag=2"></video><p>结尾</p>`;
            document.body.append(container);
            const body = '开头结尾';
            const scope = {url, body, bodyEl: container, media: [], quotes: [], pictures: []};
            const layout = ((location) => (\n        ''' + layout + '''
            ))(new URL(url));
            const video = container.querySelector('video');
            try {
                const allowed = layout(scope, {url, body}).parts.find(p => p.type === 'video');
                video.controls = false;
                const withoutControls = layout(scope, {url, body}).parts.find(p => p.type === 'video');
                return {allowed, withoutControls};
            }
            finally { container.remove(); }
        ''')
        self.assertEqual(result, {
            'allowed': {'type': 'video', 'url': 'https://video.twimg.com/fixture/first.mp4?tag=2'},
            'withoutControls': {'type': 'video', 'url': ''},
        })
