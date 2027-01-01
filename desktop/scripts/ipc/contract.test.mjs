import assert from 'node:assert/strict'
import { registerHooks } from 'node:module'
import test from 'node:test'
import { checkBindings, checkCurrent, checkRegistry } from './contract.mjs'

const registry = { typed: ['metric_history'], legacy: ['list_articles'] }
const rust = {
  'src-tauri/src/main.rs': `mod commands;
    macro_rules! ipc_registry { (typed: [$($typed:ident),+], legacy: [$($legacy:ident),*]) => {
      fn ipc_handler() { tauri::generate_handler![$(commands::$typed,)+ $(commands::$legacy),*] }
    } }
    fn main() { app.invoke_handler(ipc_handler()); }`,
  'src-tauri/src/commands/mod.rs': `use tauri::command as ipc;
    #[ipc] fn metric_history() {} #[tauri::command] fn list_articles() {}
    #[cfg(test)] #[tauri::command] fn test_only() {}`,
}

test('registration must cover real commands, ignore test fixtures and be used at startup', () => {
  checkRegistry(rust, registry)
  const main = 'src-tauri/src/main.rs',
    commands = 'src-tauri/src/commands/mod.rs'
  assert.throws(
    () =>
      checkRegistry({ ...rust, [main]: rust[main].replace('$(commands::$typed,)+', '') }, registry),
    /完整交给/,
  )
  assert.throws(
    () =>
      checkRegistry(
        { ...rust, [commands]: rust[commands].replace('#[ipc]', '#[ipc(rename="other")]') },
        registry,
      ),
    /不支持 rename/,
  )
  assert.throws(
    () => checkRegistry(rust, { ...registry, legacy: [] }),
    /漏注册 commands::list_articles/,
  )
  assert.throws(() => checkRegistry(rust, { ...registry, legacy: ['metric_history'] }), /重复注册/)
  assert.throws(
    () => checkRegistry(rust, { ...registry, legacy: ['missing'] }),
    /找不到 Command 定义 commands::missing/,
  )
  assert.throws(() => checkRegistry({}, registry), /扫描为空/)
  assert.throws(() => checkRegistry(rust, { typed: [], legacy: [] }), /没有任何接口配置了自动生成/)
  assert.throws(
    () =>
      checkRegistry(
        {
          ...rust,
          'src-tauri/src/main.rs': 'fn main() { app.invoke_handler(tauri::generate_handler![]); }',
        },
        registry,
      ),
    /同一份注册清单/,
  )
})

test('stale or absent bindings are rejected even when the TS signature is unchanged', () => {
  const original = `// generated\ninvoke('sync_metrics', { id })\n`
  checkCurrent('commands.ts', original.replaceAll('\n', '\r\n'), original)
  assert.throws(
    () => checkCurrent('commands.ts', undefined, original),
    /commands.ts:1:1: 找不到自动生成的文件/,
  )
  assert.throws(
    () => checkCurrent('commands.ts', original.replace('{ id }', '{ articleId: id }'), original),
    /commands.ts:2/,
  )
})

test('coverage uses actual Rust command locations and only clears after the final registration is covered', () => {
  const generated = 'src/api/generated/commands.ts'
  const source = `import { invoke as run } from '@tauri-apps/api/core'; run('metric_history')`
  const definitions = checkRegistry(rust, registry)
  assert.throws(
    () => checkBindings({ [generated]: source }, registry, definitions),
    /list_articles @ src-tauri\/src\/commands\/mod.rs:2:\d+：未找到前端调用/,
  )
  const complete = { typed: [...registry.typed, ...registry.legacy], legacy: [] }
  const bindings = { [generated]: `${source}; run('list_articles')` }
  assert.match(checkBindings(bindings, complete, checkRegistry(rust, complete)), /100.00%/)
})

for (const [change, before, after] of [
  ['return field', '{ title: string }', '{ name: string }'],
  ['enum', '"ok" | "error"', '"ok" | "failed"'],
  ['fixed array', '[number, number]', '[number]'],
  ['nullable vs missing', '{ value: string | null }', '{ value?: string }'],
]) {
  test(`binding drift identifies expected and actual ${change}`, () => {
    const prefix = `// generated\nexport type Result = ${'string | '.repeat(14)}`
    assert.throws(
      () => checkCurrent('commands.ts', prefix + before, prefix + after),
      error => {
        assert.match(error.message, /commands.ts:2:\d+: 前端自动生成的文件与后端接口定义不一致/)
        const [, expected, actual] = error.message.split('\n')
        assert.ok(expected.includes(JSON.stringify(after).slice(1, -1)))
        assert.ok(actual.includes(JSON.stringify(before).slice(1, -1)))
        return true
      },
    )
  })
}

test('IPC must not escape src/api through aliases, dynamic imports or re-exports', () => {
  for (const source of [
    `import { invoke as run } from '@tauri-apps/api/core'; run('metric_history')`,
    `import * as core from '@tauri-apps/api/core'; const k='invoke'; core[k]('sync_metrics')`,
    `const {core}=await import('@tauri-apps/api'); const k='invoke'; core[k]('sync_metrics')`,
    `export * as bridge from '@tauri-apps/api/core'`,
    `export { core } from '@tauri-apps/api'`,
  ])
    assert.throws(() => checkBindings({ 'src/bad.ts': source }, registry), /ARCH-008/)
})

async function mockFrontend(t) {
  // Resolve Vite's extensionless TS import for the Node test only.
  const hook = registerHooks({
    resolve(specifier, context, next) {
      return next(
        ['./generated/commands', './response'].includes(specifier) ? `${specifier}.ts` : specifier,
        context,
      )
    },
  })
  globalThis.window = globalThis
  const { mockIPC, clearMocks } = await import('@tauri-apps/api/mocks')
  t.after(() => {
    clearMocks()
    delete globalThis.window
    hook.deregister()
  })
  return mockIPC
}

const success = data => ({ code: 200, message: '操作成功', data, extendData: null })
const failure = (message, extendData = null) => ({ code: 500, message, data: null, extendData })

test('public API sends the correct operation once, including on rejection', async t => {
  const mockIPC = await mockFrontend(t)
  const { metricHistory, syncMetrics } = await import('../../src/api/library.ts')
  const calls = []
  const empty = { rows: [], latest: [null, null, null, null, null] }
  mockIPC((name, args) => {
    calls.push([name, args])
    return args.id === 'denied' ? Promise.reject(failure('denied')) : success(empty)
  })
  assert.deepEqual(await metricHistory('100'), empty)
  assert.deepEqual(await syncMetrics('101'), empty)
  await assert.rejects(syncMetrics('denied'), { message: 'denied', code: 500 })
  assert.deepEqual(calls, [
    ['metric_history', { id: '100' }],
    ['sync_metrics', { id: '101' }],
    ['sync_metrics', { id: 'denied' }],
  ])
})

test('response adapter preserves false, null and structured errors without hiding transport failures', async () => {
  const { unwrapResponse, CommandResponseError } = await import('../../src/api/response.ts')
  const unwrap = (data, ...mode) => unwrapResponse(Promise.resolve(data), ...mode)
  assert.equal(await unwrap(success(false)), false)
  assert.equal(await unwrap(success(0)), 0)
  assert.equal(await unwrap(success(null), 'nullable'), null)
  assert.equal(await unwrap(success(null), 'empty'), null)
  assert.equal(await unwrap(success(false), 'nullable'), false)
  await assert.rejects(unwrap(success(null)), TypeError)
  await assert.rejects(unwrap(success(false), 'empty'), TypeError)
  for (const mode of [[], ['nullable'], ['empty']]) {
    await assert.rejects(unwrap(success(undefined), ...mode), TypeError)
  }
  const error = failure('查询失败', { progress: 0 })
  const assertError = reason => {
    assert.ok(reason instanceof CommandResponseError)
    assert.equal(String(reason), '查询失败')
    assert.equal(reason.code, 500)
    assert.deepEqual(reason.extendData, { progress: 0 })
    return true
  }
  await assert.rejects(unwrapResponse(Promise.reject(error)), assertError)
  await assert.rejects(unwrap(error), assertError)
  await assert.rejects(
    unwrapResponse(Promise.reject('invalid args `id`')),
    reason => reason === 'invalid args `id`',
  )
  const transport = new Error('连接断开')
  await assert.rejects(unwrapResponse(Promise.reject(transport)), reason => reason === transport)
  await assert.rejects(unwrapResponse(Promise.reject(success(false))), TypeError)
  for (const malformed of [
    false,
    null,
    { code: 200, message: 'ok', data: false },
    { ...success(false), code: '200' },
    { ...success(false), extendData: [] },
    { ...error, data: false },
  ]) {
    await assert.rejects(unwrap(malformed), TypeError)
  }
})

test('public APIs enforce required, nullable and no-data successes', async t => {
  const mockIPC = await mockFrontend(t)
  const { listArticles, importArchive, setFavorite } = await import('../../src/api/library.ts')
  const payloads = { list_articles: null, import_archive: null, set_favorite: null }
  mockIPC(name => success(payloads[name]))
  await assert.rejects(listArticles(), TypeError)
  assert.equal(await importArchive(() => {}), null)
  assert.equal(await setFavorite('7', true), undefined)

  payloads.list_articles = undefined
  payloads.import_archive = undefined
  payloads.set_favorite = false
  await assert.rejects(listArticles(), TypeError)
  await assert.rejects(
    importArchive(() => {}),
    TypeError,
  )
  await assert.rejects(setFavorite('7', true), TypeError)
})

test('task API sends exact payloads, forwards progress and checks raw screenshots', async t => {
  const mockIPC = await mockFrontend(t)
  const api = await import('../../src/api/batch.ts')
  const calls = [],
    events = []
  const data = new Uint8Array([255, 216, 255]).buffer
  mockIPC((name, args) => {
    calls.push([name, args])
    if (name === 'watch_batch') args.progress.onmessage({ type: 'paused', reason: '检查登录' })
    if (name === 'short_post_screenshot') return args.handle === 'one' ? data : [1, 2, 3]
    if (name === 'batch_screenshot') return [data, new ArrayBuffer(0), [1, 2, 3]][args.index]
    return success(
      {
        batch_history: { records: [], operations: [], prior: [], pending: [] },
        batch_details: [],
        short_post_history: [],
        short_post_details: [],
      }[name] ?? null,
    )
  })
  await api.batchHistory()
  await api.batchDetails(7)
  assert.deepEqual(await api.shortPostHistory(true), [])
  assert.deepEqual(calls.at(-1)[1], { latestOnly: true })
  assert.deepEqual(await api.shortPostDetails(8), [])
  assert.deepEqual(calls.at(-1)[1], { id: 8 })
  await api.watchBatch(event => events.push(event))
  assert.deepEqual(events, [{ type: 'paused', reason: '检查登录' }])
  assert.equal(await api.batchScreenshot(7, 1, 0), data)
  assert.equal((await api.batchScreenshot(7, 1, 1)).byteLength, 0)
  await assert.rejects(api.batchScreenshot(7, 1, 2), TypeError)
  await assert.rejects(api.batchScreenshot(7, 1, -1), RangeError)
  await assert.rejects(api.batchScreenshot(2 ** 53, 1, 0), RangeError)
  assert.deepEqual(
    calls.map(([name]) => name),
    [
      'batch_history',
      'batch_details',
      'short_post_history',
      'short_post_details',
      'watch_batch',
      'batch_screenshot',
      'batch_screenshot',
      'batch_screenshot',
    ],
  )
  assert.deepEqual(calls[1][1], { id: 7 })
  assert.deepEqual(calls[5][1], { id: 7, sequence: 1, index: 0 })
  assert.equal(await api.shortPostScreenshot(8, 'one'), data)
  assert.deepEqual(calls.at(-1)[1], { id: 8, handle: 'one' })
  await assert.rejects(api.shortPostScreenshot(8, 'bad'), TypeError)
  await assert.rejects(api.shortPostScreenshot(2 ** 53, 'one'), RangeError)
})

test('follow and settings wrappers keep flat arguments and rejection', async t => {
  const mockIPC = await mockFrontend(t)
  const accounts = await import('../../src/api/accounts.ts')
  const browser = await import('../../src/api/browser.ts')
  const settings = { active: 'local', localUrl: 'http://127.0.0.1:9222', dockerUrl: '' }
  const plan = {
    enabled: false,
    times: [],
    scope: ['post'],
    post: { enabled: true, interval: 10, unit: 'minutes' },
    youtube: { enabled: true, times: ['08:00'], poToken: false, useGpu: false },
  }
  const profile = { platform: 'x', handle: 'sample', url: 'https://x.com/sample' }
  const follow = { ...profile, id: 7, name: '示例', notes: '', enabled: true }
  const responses = {
    browser_settings: settings,
    collection_settings: { settings, plan },
    test_browser: '已连接',
    list_follows: [follow],
    parse_profile: profile,
    follow: 7,
    youtube_avatars: { channel: 'data:image/png;base64,AA==' },
    collection_accounts: [{ handle: 'sample', name: '示例', syllables: ['shi', 'li'] }],
  }
  const calls = []
  mockIPC((cmd, args) => {
    calls.push([cmd, args])
    return cmd === 'open_profile'
      ? Promise.reject(failure('账号不存在'))
      : success(responses[cmd] ?? null)
  })
  assert.deepEqual(await browser.browserSettings(), settings)
  assert.deepEqual(await browser.collectionSettings(), { settings, plan })
  await browser.saveCollectionSettings({ settings, plan })
  assert.equal(await browser.selectYoutubeCookies(), null)
  await browser.saveCollectionSettings({ settings, plan }, 'replace')
  await browser.saveCollectionSettings({ settings, plan }, 'clear')
  assert.equal(await browser.selectBilibiliCookies(), null)
  await browser.saveCollectionSettings({ settings, plan }, undefined, 'replace')
  await browser.saveCollectionSettings({ settings, plan }, 'replace', 'clear')
  assert.equal(await browser.testBrowser(settings), '已连接')
  assert.deepEqual(await accounts.listFollows(), [follow])
  assert.deepEqual(await accounts.parseProfile(profile.url), profile)
  assert.equal(await accounts.follow(profile.url, '示例', ''), 7)
  await accounts.refreshYoutubeProfile(7)
  assert.deepEqual(await accounts.youtubeAvatars(), responses.youtube_avatars)
  await accounts.editFollow(7, '示例', '备注')
  await accounts.setCollectionEnabled(7, false)
  await accounts.unfollow(7)
  await assert.rejects(accounts.openProfile(7), { message: '账号不存在', code: 500 })
  assert.deepEqual(await browser.collectionAccounts(), responses.collection_accounts)
  assert.deepEqual(calls, [
    ['browser_settings', {}],
    ['collection_settings', {}],
    ['save_collection_settings', { settings, plan }],
    ['select_youtube_cookies', {}],
    ['save_collection_settings', { settings, plan: { ...plan, cookieAction: 'replace' } }],
    ['save_collection_settings', { settings, plan: { ...plan, cookieAction: 'clear' } }],
    ['select_bilibili_cookies', {}],
    ['save_collection_settings', { settings, plan: { ...plan, bilibiliCookieAction: 'replace' } }],
    [
      'save_collection_settings',
      { settings, plan: { ...plan, cookieAction: 'replace', bilibiliCookieAction: 'clear' } },
    ],
    ['test_browser', { settings }],
    ['list_follows', {}],
    ['parse_profile', { url: profile.url }],
    [
      'follow',
      { url: profile.url, name: '示例', notes: '', youtubeEnabled: null, bilibiliEnabled: null },
    ],
    ['refresh_youtube_profile', { id: 7 }],
    ['youtube_avatars', {}],
    ['edit_follow', { id: 7, name: '示例', notes: '备注' }],
    ['set_collection_enabled', { id: 7, enabled: false }],
    ['unfollow', { id: 7 }],
    ['open_profile', { id: 7 }],
    ['collection_accounts', {}],
  ])
})

test('collection and library wrappers keep channels, nullable cancellation and exact keys', async t => {
  const mockIPC = await mockFrontend(t)
  const browser = await import('../../src/api/browser.ts')
  const batch = await import('../../src/api/batch.ts')
  const library = await import('../../src/api/library.ts')
  const calls = [],
    events = []
  let canceled = true
  const counts = { total: 1, added: 1, updated: 0, skipped: 0, failed: 0 }
  const report = { root: '选中的目录', ...counts, issues: [] }
  const repairProgress = { phase: 'downloading', done: 0, total: 1, failed: 0, item: '图片/001' }
  const batchProgress = {
    planned: 1,
    saved: 0,
    index: 1,
    articles: 1,
    title: '示例',
    progress: repairProgress,
  }
  mockIPC((cmd, { progress, ...args }) => {
    calls.push([cmd, args])
    if (progress) assert.match(JSON.parse(JSON.stringify(progress)), /^__CHANNEL__:\d+$/)
    switch (cmd) {
      case 'import_archive':
        if (canceled) {
          canceled = false
          return success(null)
        }
        progress.onmessage(counts)
        return success(report)
      case 'repair_media':
        progress.onmessage(repairProgress)
        return success({ saved: 1, remaining: [] })
      case 'repair_batch_media':
        progress.onmessage(batchProgress)
        return success({ planned: 1, saved: 1, issues: [] })
      case 'list_articles':
      case 'search_articles':
        return success([])
      case 'get_article':
        return success({ id: '7', excerpt: null, blocks: [] })
      default:
        return success(null)
    }
  })
  const notify = event => events.push(event)
  assert.equal(await library.importArchive(notify), null)
  assert.deepEqual(events, [])
  assert.deepEqual(await library.importArchive(notify), report)
  await browser.stopAuthor()
  await batch.collectBatch(false)
  await batch.collectBatch(true, 11)
  await assert.rejects(batch.collectBatch(true, Number.NaN), RangeError)
  await batch.controlBatch('stop')
  assert.deepEqual(await library.repairMedia('7', notify), { saved: 1, remaining: [] })
  assert.deepEqual(await batch.repairBatchMedia(11, notify), { planned: 1, saved: 1, issues: [] })
  assert.deepEqual(await library.listArticles(), [])
  assert.deepEqual(await library.searchArticles('示例'), [])
  await library.setFavorite('7', true)
  await library.openSource('7')
  assert.equal((await library.getArticle('7')).id, '7')
  assert.deepEqual(events, [counts, repairProgress, batchProgress])
  assert.deepEqual(calls, [
    ['import_archive', {}],
    ['import_archive', {}],
    ['stop_author', {}],
    ['collect_batch', { retry: false, source: null }],
    ['collect_batch', { retry: true, source: 11 }],
    ['control_batch', { action: 'stop' }],
    ['repair_media', { id: '7' }],
    ['repair_batch_media', { id: 11 }],
    ['list_articles', {}],
    ['search_articles', { query: '示例' }],
    ['set_favorite', { id: '7', enabled: true }],
    ['open_source', { id: '7' }],
    ['get_article', { id: '7' }],
  ])
})

test('library view displays and sorts lossless metrics and relevance ranks', async t => {
  const mockIPC = await mockFrontend(t)
  const { listArticles, searchArticles } = await import('../../src/api/library.ts')
  const { compareArticles, formatArticleMetric } = await import('../../src/library/articleView.ts')
  const rows = [
    { id: 'lower', views: '9007199254740992' },
    { id: 'higher', views: '9007199254740993' },
    { id: 'safe', views: 9007199254740991 },
    { id: 'unknown', views: null },
  ]
  const hits = [
    { id: 'safe', rank: 1 },
    { id: 'higher', rank: '18446744073709551614' },
    { id: 'lower', rank: '18446744073709551615' },
    { id: 'unknown', rank: '18446744073709551615' },
  ]
  mockIPC((cmd, args) => {
    if (cmd === 'list_articles') return success(rows)
    assert.equal(cmd, 'search_articles')
    if (args.query === ' ')
      return success(hits.map(hit => ({ ...hit, rank: '18446744073709551615' })))
    assert.deepEqual(args, { query: '测试' })
    return success(hits)
  })
  const articles = await listArticles()
  const matches = new Map((await searchArticles('测试')).map(hit => [hit.id, hit]))
  const unranked = new Map((await searchArticles(' ')).map(hit => [hit.id, hit]))
  assert.equal(formatArticleMetric(articles[1].views), '9,007,199,254,740,993')
  assert.equal(formatArticleMetric(articles[2].views), '9,007,199,254,740,991')
  assert.equal(formatArticleMetric(articles[3].views), '未知')
  assert.equal(formatArticleMetric(0), '0')
  const sorted = (descending, relevance = null) =>
    [...articles]
      .sort((a, b) => compareArticles(a, b, 'views', descending, relevance))
      .map(row => row.id)
  assert.deepEqual(sorted(true), ['higher', 'lower', 'safe', 'unknown'])
  assert.deepEqual(sorted(false), ['safe', 'lower', 'higher', 'unknown'])
  assert.deepEqual(sorted(false, matches), ['safe', 'higher', 'lower', 'unknown'])
  assert.deepEqual(sorted(true, unranked), ['higher', 'lower', 'safe', 'unknown'])
})

test('image API accepts only raw ArrayBuffer and propagates rejection', async t => {
  const mockIPC = await mockFrontend(t)
  const { getCover, getMedia } = await import('../../src/api/library.ts')
  const empty = new ArrayBuffer(0),
    bytes = new Uint8Array([255, 216, 255]).buffer
  const calls = []
  mockIPC((cmd, args) => {
    calls.push([cmd, args])
    if (args.id === 'denied') return Promise.reject('读取失败')
    if (args.id === 'json') return [255, 216, 255]
    if (args.id === 'empty') return empty
    return bytes
  })
  assert.equal(await getCover('empty'), empty)
  assert.equal(await getCover('7'), bytes)
  assert.equal(await getMedia('7', 1), bytes)
  for (const [read, extra] of [
    [getCover, []],
    [getMedia, [2]],
  ]) {
    await assert.rejects(read('json', ...extra), TypeError)
    await assert.rejects(read('denied', ...extra), error => error === '读取失败')
  }
  assert.deepEqual(calls, [
    ['get_cover', { id: 'empty' }],
    ['get_cover', { id: '7' }],
    ['get_media', { id: '7', position: 1 }],
    ['get_cover', { id: 'json' }],
    ['get_cover', { id: 'denied' }],
    ['get_media', { id: 'json', position: 2 }],
    ['get_media', { id: 'denied', position: 2 }],
  ])
})

test('article version and resync APIs enforce payloads and raw ArrayBuffer images', async t => {
  const mockIPC = await mockFrontend(t)
  const { articleVersions, getArticleVersion, getVersionCover, getVersionMedia, resyncArticle } =
    await import('../../src/api/library.ts')
  const bytes = new Uint8Array([71, 73, 70, 56]).buffer
  const empty = new ArrayBuffer(0)
  const calls = []
  const versionList = [
    {
      versionId: 2,
      collectedMs: 1700000000000,
      isLatest: true,
      state: 'full',
      missing: 0,
      managed: true,
    },
    {
      versionId: 1,
      collectedMs: null,
      isLatest: false,
      state: 'full',
      missing: 1,
      managed: false,
    },
  ]
  const article = {
    id: '7',
    url: 'https://x.com/example/status/7',
    handle: '@example',
    author: '示例',
    title: '新版标题',
    excerpt: null,
    state: 'full',
    published_ms: null,
    published: null,
    blocks: [{ kind: 'text', text: '正文', missing: null }],
  }
  mockIPC((cmd, args) => {
    calls.push([cmd, args])
    if (cmd === 'article_versions') return success(versionList)
    if (cmd === 'get_article_version') return success(article)
    if (cmd === 'resync_article') {
      if (args.id === 'deleted')
        return Promise.reject(failure('原帖已删除，未新增版本，本地文章已保留'))
      return success({
        id: '7',
        versionId: 2,
        collectedMs: 1700000000000,
        missing: [],
        restricted: false,
        versions: versionList,
        article,
      })
    }
    if (cmd === 'get_version_cover') {
      if (args.id === 'empty') return empty
      if (args.id === 'json') return [71, 73, 70, 56]
      return bytes
    }
    if (cmd === 'get_version_media') {
      if (args.id === 'denied') return Promise.reject('读取失败')
      return bytes
    }
    throw new Error(`unexpected command ${cmd}`)
  })

  assert.deepEqual(await articleVersions('7'), versionList)
  assert.deepEqual(await getArticleVersion('7', 1), article)
  assert.equal((await resyncArticle('7')).versionId, 2)
  await assert.rejects(resyncArticle('deleted'), /原帖已删除/)
  assert.equal(await getVersionCover('empty', 1), empty)
  assert.equal(await getVersionCover('7', 2), bytes)
  assert.equal(await getVersionMedia('7', 2, 1), bytes)
  await assert.rejects(getVersionCover('json', 1), TypeError)
  await assert.rejects(getVersionMedia('denied', 1, 1), error => error === '读取失败')

  assert.deepEqual(calls, [
    ['article_versions', { id: '7' }],
    ['get_article_version', { id: '7', versionId: 1 }],
    ['resync_article', { id: '7' }],
    ['resync_article', { id: 'deleted' }],
    ['get_version_cover', { id: 'empty', versionId: 1 }],
    ['get_version_cover', { id: '7', versionId: 2 }],
    ['get_version_media', { id: '7', versionId: 2, position: 1 }],
    ['get_version_cover', { id: 'json', versionId: 1 }],
    ['get_version_media', { id: 'denied', versionId: 1, position: 1 }],
  ])
})

test('archive video wrappers preserve grant, selector and error channels', async t => {
  const mockIPC = await mockFrontend(t)
  const { startArticleVideo, stopArticleVideo, getArticleVideoPoster, openArticleVideo } =
    await import('../../src/api/library.ts')
  const calls = []
  const grant = { playbackId: 'random-id', url: 'http://127.0.0.1:12345/article-video/random-id' }
  const jpeg = Uint8Array.of(255, 216, 255, 217).buffer
  const empty = new ArrayBuffer(0)
  mockIPC((cmd, args) => {
    calls.push([cmd, args])
    if (cmd === 'start_article_video') {
      if (args.id === 'denied') return Promise.reject(failure('视频不可读取'))
      return success(grant)
    }
    if (cmd === 'stop_article_video') return success(null)
    if (cmd === 'get_article_video_poster') return args.versionId === null ? jpeg : empty
    if (cmd === 'open_article_video') {
      if (args.id === 'denied') return Promise.reject(failure('无法打开视频'))
      return success(null)
    }
    throw new Error(`unexpected command ${cmd}`)
  })
  assert.deepEqual(await startArticleVideo('7', null, 1), grant)
  assert.deepEqual(await startArticleVideo('7', 5, 2), grant)
  await assert.rejects(startArticleVideo('denied', null, 1), /视频不可读取/)
  await stopArticleVideo(grant.playbackId)
  assert.equal(await getArticleVideoPoster('7', null, 1), jpeg)
  assert.equal(await getArticleVideoPoster('7', 5, 2), empty)
  await openArticleVideo('7', 5, 2)
  await assert.rejects(openArticleVideo('denied', null, 1), /无法打开视频/)
  assert.deepEqual(calls, [
    ['start_article_video', { id: '7', versionId: null, position: 1 }],
    ['start_article_video', { id: '7', versionId: 5, position: 2 }],
    ['start_article_video', { id: 'denied', versionId: null, position: 1 }],
    ['stop_article_video', { playbackId: 'random-id' }],
    ['get_article_video_poster', { id: '7', versionId: null, position: 1 }],
    ['get_article_video_poster', { id: '7', versionId: 5, position: 2 }],
    ['open_article_video', { id: '7', versionId: 5, position: 2 }],
    ['open_article_video', { id: 'denied', versionId: null, position: 1 }],
  ])
})

test('task presentation distinguishes discovery, overall status and skipped operations', async () => {
  const view = await import('../../src/collection/batchView.ts')
  const row = { discoveryStatus: 'success', overallStatus: 'partial' }
  assert.equal(view.status(row), '全部成功')
  assert.equal(view.batchStatus(row), '部分失败')
  assert.equal(
    view.postResult({ success: 2, total: 3, added: 7, failed: 1 }),
    '作者成功 2/3 位，入库 7 条，失败 1 位',
  )
  assert.equal(view.operationResult({ kind: 'metrics', outcome: 'skipped' }), '跳过 1 篇')
  assert.equal(view.operationStatus.skipped, '有跳过')
  assert.equal(view.missingMedia(1, 4), '1 篇文章缺失 4 项媒体')
  const log = { handle: 'alice', sequence: 1, outcome: 'retry', report: { added: 2, skipped: 3 } }
  assert.equal(view.attemptResult(log), '部分成功 · 待重试')
  assert.equal(view.attemptResult({ ...log, outcome: 'failed' }), '部分成功 · 待处理')
  assert.equal(view.attemptResult({ outcome: 'failed', report: null }), '失败 · 待处理')
  const retry = { ...log, sequence: 3, report: { skipped: 5 } }
  assert.equal(view.paywallTotal([retry, log, { ...log, handle: 'bob' }]), 8)
  assert.match(view.collectionRange({ from: 0, to: 86400000 }), /1970.* ～ 1970/)
})

test('short post wrappers keep quote-slot addressing and validate binary data', async t => {
  const mockIPC = await mockFrontend(t)
  const { listShortPosts, getShortPostMedia } = await import('../../src/api/library.ts')
  const calls = []
  const image = Uint8Array.of(255, 216, 255, 217).buffer
  const video = Uint8Array.of(0x1a, 0x45, 0xdf, 0xa3, 255).buffer
  mockIPC((cmd, args) => {
    calls.push([cmd, args])
    if (cmd === 'list_short_posts') return success([])
    if (cmd !== 'get_short_post_media') throw new Error(`unexpected command ${cmd}`)
    if (args.id === 'offline') return Promise.reject('媒体不可用')
    if (args.id === 'json') return []
    if (args.id === 'empty') return new ArrayBuffer(0)
    return args.position === 1 && !args.preview ? video : image
  })
  assert.deepEqual(await listShortPosts(), [])
  assert.deepEqual(await (await getShortPostMedia('7', 1, 1, 'preview')).arrayBuffer(), image)
  assert.deepEqual(await (await getShortPostMedia('7', 1, 0, 'image')).arrayBuffer(), image)
  const playback = await getShortPostMedia('7', 1, 1, 'video')
  assert.equal(playback.type, 'video/webm')
  assert.deepEqual(await playback.arrayBuffer(), video)
  await assert.rejects(getShortPostMedia('offline', 1, 1, 'video'), error => error === '媒体不可用')
  await assert.rejects(getShortPostMedia('json', 0, 0, 'image'), TypeError)
  await assert.rejects(getShortPostMedia('empty', 0, 0, 'preview'), TypeError)
  assert.deepEqual(calls.slice(0, 4), [
    ['list_short_posts', {}],
    ['get_short_post_media', { id: '7', depth: 1, position: 1, preview: true }],
    ['get_short_post_media', { id: '7', depth: 1, position: 0, preview: false }],
    ['get_short_post_media', { id: '7', depth: 1, position: 1, preview: false }],
  ])
})

test('Bilibili wrappers use BV/task/UID keys and retain nullable, empty and raw responses', async t => {
  const mockIPC = await mockFrontend(t)
  const bili = await import('../../src/api/bilibili.ts')
  const accounts = await import('../../src/api/accounts.ts')
  const calls = []
  const raw = new ArrayBuffer(4)
  const profile = { channelId: '123', name: '合成UP主', url: 'https://space.bilibili.com/123' }
  const metrics = { latest: { views: null, likes: null, comments: null }, snapshots: [] }
  mockIPC((cmd, args) => {
    calls.push([cmd, args])
    switch (cmd) {
      case 'preview_bilibili_profile':
        return success(profile)
      case 'bilibili_avatars':
        return success({ 123: 'data:image/png;base64,AA==' })
      case 'bilibili_run_state':
      case 'bilibili_channel_id':
        return success(null)
      case 'bilibili_channels':
      case 'bilibili_history':
      case 'list_bilibili_videos':
        return success([])
      case 'bilibili_details':
        return success({ task: { id: args.taskId }, attempts: [], run: null })
      case 'get_bilibili_video':
        return success({ summary: { bvid: args.bvid }, parts: [] })
      case 'get_bilibili_cover':
        return raw
      case 'bilibili_metric_history':
      case 'sync_bilibili_metrics':
        return success(metrics)
      case 'bilibili_favorite_count':
        return success(0)
      default:
        return success(null)
    }
  })
  assert.deepEqual(await accounts.previewBilibiliProfile(profile.url), profile)
  assert.equal(await accounts.refreshBilibiliProfile(7), undefined)
  assert.deepEqual(await accounts.bilibiliAvatars(), { 123: 'data:image/png;base64,AA==' })
  assert.deepEqual(await bili.bilibiliHistory(), [])
  assert.deepEqual(await bili.bilibiliDetails(7), { task: { id: 7 }, attempts: [], run: null })
  assert.equal(await bili.bilibiliRunState(), null)
  assert.equal(await bili.bilibiliRunState(7), null)
  assert.equal(await bili.controlBilibiliRun(7, 'continue'), undefined)
  assert.deepEqual(await bili.listBilibiliVideos({ favoritesOnly: true, sort: 'likes' }), [])
  assert.deepEqual(await bili.bilibiliChannels(), [])
  assert.equal(await bili.bilibiliChannelId(7), null)
  assert.deepEqual(await bili.getBilibiliVideo('BV0000000001'), {
    summary: { bvid: 'BV0000000001' },
    parts: [],
  })
  assert.equal(await bili.getBilibiliCover('BV0000000001'), raw)
  assert.equal(await bili.setBilibiliFavorite('BV0000000001', false), undefined)
  assert.equal(await bili.bilibiliFavoriteCount(), 0)
  assert.equal(await bili.openBilibiliSource('BV0000000001'), undefined)
  assert.equal(await bili.openBilibiliSource('BV0000000001', 2), undefined)
  assert.equal(await bili.openBilibiliChannel('123'), undefined)
  assert.deepEqual(await bili.bilibiliMetricHistory('BV0000000001'), metrics)
  assert.deepEqual(await bili.syncBilibiliMetrics('BV0000000001'), metrics)
  assert.deepEqual(calls, [
    ['preview_bilibili_profile', { url: profile.url }],
    ['refresh_bilibili_profile', { id: 7 }],
    ['bilibili_avatars', {}],
    ['bilibili_history', {}],
    ['bilibili_details', { taskId: 7 }],
    ['bilibili_run_state', { taskId: null }],
    ['bilibili_run_state', { taskId: 7 }],
    ['control_bilibili_run', { taskId: 7, action: 'continue' }],
    ['list_bilibili_videos', { query: { favoritesOnly: true, sort: 'likes' } }],
    ['bilibili_channels', {}],
    ['bilibili_channel_id', { accountId: 7 }],
    ['get_bilibili_video', { bvid: 'BV0000000001' }],
    ['get_bilibili_cover', { bvid: 'BV0000000001' }],
    ['set_bilibili_favorite', { bvid: 'BV0000000001', enabled: false }],
    ['bilibili_favorite_count', {}],
    ['open_bilibili_source', { bvid: 'BV0000000001', part: null }],
    ['open_bilibili_source', { bvid: 'BV0000000001', part: 2 }],
    ['open_bilibili_channel', { channelId: '123' }],
    ['bilibili_metric_history', { bvid: 'BV0000000001' }],
    ['sync_bilibili_metrics', { bvid: 'BV0000000001' }],
  ])
})

test('Bilibili wrappers reject JSON covers and preserve structured business errors', async t => {
  const mockIPC = await mockFrontend(t)
  const bili = await import('../../src/api/bilibili.ts')
  const accounts = await import('../../src/api/accounts.ts')
  mockIPC((cmd, args) => {
    if (cmd === 'get_bilibili_cover') {
      if (args.bvid === 'empty') return new ArrayBuffer(0)
      if (args.bvid === 'json') return []
      return Promise.reject('封面不可用')
    }
    return Promise.reject(failure('B 站业务拒绝'))
  })
  assert.equal((await bili.getBilibiliCover('empty')).byteLength, 0)
  await assert.rejects(bili.getBilibiliCover('json'), TypeError)
  await assert.rejects(bili.getBilibiliCover('failure'), e => e === '封面不可用')
  for (const call of [
    () => bili.bilibiliHistory(),
    () => bili.bilibiliDetails(7),
    () => bili.bilibiliRunState(7),
    () => bili.controlBilibiliRun(7, 'pause'),
    () => bili.listBilibiliVideos(),
    () => bili.bilibiliChannels(),
    () => bili.bilibiliChannelId(7),
    () => bili.getBilibiliVideo('missing'),
    () => bili.setBilibiliFavorite('missing', true),
    () => bili.bilibiliFavoriteCount(),
    () => bili.openBilibiliSource('missing'),
    () => bili.openBilibiliChannel('123'),
    () => bili.bilibiliMetricHistory('missing'),
    () => bili.syncBilibiliMetrics('missing'),
    () => accounts.previewBilibiliProfile('bad'),
    () => accounts.refreshBilibiliProfile(7),
    () => accounts.bilibiliAvatars(),
  ])
    await assert.rejects(call(), { code: 500, message: 'B 站业务拒绝' })
})

test('YouTube wrappers preserve nullable channel IDs, task keys and raw covers', async t => {
  const mockIPC = await mockFrontend(t)
  const yt = await import('../../src/api/youtube.ts')
  const calls = []
  const bytes = Uint8Array.of(137, 80, 78, 71).buffer
  const empty = new ArrayBuffer(0)
  mockIPC((cmd, args) => {
    calls.push([cmd, args])
    switch (cmd) {
      case 'list_youtube_videos':
      case 'youtube_history':
        return success([])
      case 'youtube_details':
        return Promise.reject(failure('找不到原 YouTube 采集任务'))
      case 'youtube_channel_id':
        return success(args.accountId === 1 ? null : 'UC0000000000000000000000')
      case 'get_youtube_cover':
        if (args.id === 'empty') return empty
        if (args.id === 'json') return []
        if (args.id === 'error') return Promise.reject('封面不可用')
        return bytes
      default:
        throw new Error(`unexpected command ${cmd}`)
    }
  })
  assert.deepEqual(
    await yt.listYoutubeVideos({
      keyword: '测试',
      fromDate: '2026-05-01',
      toDate: '2026-05-02',
      offset: 1,
    }),
    [],
  )
  assert.deepEqual(await yt.youtubeHistory(), [])
  await assert.rejects(yt.youtubeDetails(7), { code: 500, message: '找不到原 YouTube 采集任务' })
  assert.equal(await yt.youtubeChannelId(1), null)
  assert.equal(await yt.youtubeChannelId(2), 'UC0000000000000000000000')
  assert.equal(await yt.getYoutubeCover('asset'), bytes)
  assert.equal(await yt.getYoutubeCover('empty'), empty)
  await assert.rejects(yt.getYoutubeCover('json'), TypeError)
  await assert.rejects(yt.getYoutubeCover('error'), error => error === '封面不可用')
  assert.deepEqual(calls, [
    [
      'list_youtube_videos',
      { query: { keyword: '测试', fromDate: '2026-05-01', toDate: '2026-05-02', offset: 1 } },
    ],
    ['youtube_history', {}],
    ['youtube_details', { taskId: 7 }],
    ['youtube_channel_id', { accountId: 1 }],
    ['youtube_channel_id', { accountId: 2 }],
    ...['asset', 'empty', 'json', 'error'].map(id => ['get_youtube_cover', { id }]),
  ])
})

test('favorite wrappers send exact local commands and preserve zero and business rejection', async t => {
  const mockIPC = await mockFrontend(t)
  const { setShortPostFavorite } = await import('../../src/api/library.ts')
  const { listYoutubeVideos, setYoutubeFavorite, youtubeFavoriteCount } =
    await import('../../src/api/youtube.ts')
  const calls = []
  mockIPC((cmd, args) => {
    calls.push([cmd, args])
    switch (cmd) {
      case 'youtube_favorite_count':
        return success(0)
      case 'list_youtube_videos':
        return success([])
      case 'set_short_post_favorite':
        return success(null)
      case 'set_youtube_favorite':
        return args.id === 'missing' ? Promise.reject(failure('未找到已归档视频')) : success(null)
      default:
        throw new Error(`unexpected command ${cmd}`)
    }
  })
  assert.equal(await youtubeFavoriteCount(), 0)
  assert.deepEqual(await listYoutubeVideos({ favoritesOnly: true, keyword: '关键词' }), [])
  assert.equal(await setShortPostFavorite('7', true), undefined)
  assert.equal(await setYoutubeFavorite('Example_V01', false), undefined)
  await assert.rejects(setYoutubeFavorite('missing', true), {
    code: 500,
    message: '未找到已归档视频',
  })
  assert.deepEqual(calls, [
    ['youtube_favorite_count', {}],
    ['list_youtube_videos', { query: { favoritesOnly: true, keyword: '关键词' } }],
    ['set_short_post_favorite', { id: '7', enabled: true }],
    ['set_youtube_favorite', { id: 'Example_V01', enabled: false }],
    ['set_youtube_favorite', { id: 'missing', enabled: true }],
  ])
})

test('collectContent submits explicit authors or a raw link and preserves each result', async t => {
  const mockIPC = await mockFrontend(t)
  const { collectContent } = await import('../../src/api/collection.ts')
  const calls = []
  const events = []
  const mixed = {
    mode: 'authors',
    articles: { type: 'failed', message: '浏览器不可用' },
    posts: { type: 'task', status: 'success' },
  }
  const link = { mode: 'link', content: 'post', id: '750', existing: false, warnings: [] }
  const youtube = { mode: 'youtube', taskId: 7, status: 'success', videoId: null, existing: null }
  mockIPC((cmd, args) => {
    assert.equal(cmd, 'collect_content')
    assert.match(JSON.parse(JSON.stringify(args.progress)), /^__CHANNEL__:\d+$/)
    calls.push(args.request)
    if (args.request.mode === 'link') return success(link)
    if (args.request.mode === 'youtubeChannels') return success(youtube)
    args.progress.onmessage({ type: 'authorFinished', ended: 1234 })
    return success(mixed)
  })
  const authors = {
    mode: 'authors',
    platform: 'x',
    content: ['Articles', 'post'],
    author: 'sample',
  }
  const pasted = { mode: 'link', url: 'https://x.com/sample/status/750' }
  assert.deepEqual(await collectContent(authors, event => events.push(event)), mixed)
  assert.deepEqual(await collectContent(pasted, event => events.push(event)), link)
  const channels = { mode: 'youtubeChannels', accountIds: [7], days: 1 }
  assert.deepEqual(await collectContent(channels, event => events.push(event)), youtube)
  assert.deepEqual(calls, [authors, pasted, channels])
  assert.deepEqual(events, [{ type: 'authorFinished', ended: 1234 }])
})
