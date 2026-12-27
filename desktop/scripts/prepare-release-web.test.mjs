import assert from 'node:assert/strict'
import { spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import {
  copyFile,
  mkdir,
  mkdtemp,
  readFile,
  readdir,
  rename,
  rm,
  symlink,
  writeFile,
} from 'node:fs/promises'
import { request } from 'node:http'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import test from 'node:test'

const linux = { skip: process.platform !== 'linux', timeout: 15_000 }
const html =
  '<!doctype html><title>已打包</title><script type="module" src="/assets/app.js"></script>'
const asset = 'export const packaged = true\n'

async function fixture(t) {
  const tmp = await mkdtemp(join(tmpdir(), 'social release web '))
  t.after(() => rm(tmp, { recursive: true, force: true }))
  const desktop = join(tmp, 'checkout/desktop')
  const vendor = join(tmp, 'checkout/vendor/youtube-video-download-help-skill')
  for (const relative of [
    'package-lock.json',
    'scripts/prepare-release-web.mjs',
    'scripts/release-web-server.mjs',
    'src-tauri/tauri.conf.json',
    'src-tauri/tauri.linux.conf.json',
    'resources/linux/web/.gitkeep',
    'resources/linux/video-download/.gitkeep',
  ]) {
    const target = join(desktop, relative)
    await mkdir(dirname(target), { recursive: true })
    await copyFile(new URL(`../${relative}`, import.meta.url), target)
  }
  const config = JSON.parse(
    await readFile(join(desktop, 'src-tauri/tauri.linux.conf.json'), 'utf8'),
  )
  const resources = Object.fromEntries(
    Object.entries(config.bundle.resources).map(([source, name]) => [
      name,
      resolve(desktop, 'src-tauri', source),
    ]),
  )
  const web = resources['web/']
  const video = resources['video-download/']
  assert.deepEqual(await readdir(web), ['.gitkeep'])
  assert.deepEqual(await readdir(video), ['.gitkeep'])
  for (const pkg of [
    'python3',
    'python3-venv',
    'ffmpeg',
    'gstreamer1.0-libav',
    'gstreamer1.0-plugins-good',
  ]) {
    assert.ok(config.bundle.linux.deb.depends.includes(pkg))
  }
  for (const file of [
    'LICENSE',
    'scripts/download_video.py',
    'scripts/utils.py',
    'scripts/x_workspace_download.py',
    'scripts/__pycache__/protected.pyc',
    '.git',
    '.env',
    'cookies.txt',
    'venv/bin/yt-dlp',
  ]) {
    const path = join(vendor, file)
    await mkdir(dirname(path), { recursive: true })
    await writeFile(path, file)
  }
  await symlink(new URL('../node_modules', import.meta.url), join(desktop, 'node_modules'))
  for (const [relative, contents] of [
    ['src/example.ts', 'development source'],
    ['.local/data/library.sqlite', 'synthetic private data'],
    ['dist/index.html', html],
    ['dist/assets/app.js', asset],
  ]) {
    const target = join(desktop, relative)
    await mkdir(dirname(target), { recursive: true })
    await writeFile(target, contents)
  }
  const prepare = () =>
    spawnSync(process.execPath, [join(desktop, 'scripts/prepare-release-web.mjs')], {
      cwd: tmp,
      encoding: 'utf8',
      timeout: 10_000,
    })
  const { app } = JSON.parse(await readFile(join(desktop, 'src-tauri/tauri.conf.json'), 'utf8'))
  return { desktop, prepare, tmp, web, video, csp: app.security.csp }
}

test(
  'prepare-release-web replaces stale web and video resources using explicit runtime files',
  linux,
  async t => {
    const { prepare, web, video } = await fixture(t)
    await writeFile(join(web, 'stale'), 'old release')
    await writeFile(join(video, '.env'), 'old private file')
    const result = prepare()
    assert.equal(result.status, 0, result.stderr)
    assert.deepEqual((await readdir(web)).sort(), [
      '.gitkeep',
      'content-security-policy.txt',
      'dist',
      'node_modules',
      'server.mjs',
    ])
    assert.deepEqual((await readdir(join(web, 'node_modules'))).sort(), [
      '@rolldown',
      'fdir',
      'picomatch',
      'rolldown',
      'tinyglobby',
      'vite',
    ])
    const rolldownPackages = (await readdir(join(web, 'node_modules/@rolldown'))).sort()
    assert.equal(rolldownPackages.length, 2)
    assert.match(rolldownPackages[0], new RegExp(`^binding-linux-${process.arch}-`))
    assert.equal(rolldownPackages[1], 'pluginutils')
    assert.equal(await readFile(join(web, 'dist/assets/app.js'), 'utf8'), asset)
    assert.deepEqual((await readdir(video)).sort(), ['.gitkeep', 'LICENSE', 'scripts'])
    assert.deepEqual((await readdir(join(video, 'scripts'))).sort(), [
      'download_video.py',
      'utils.py',
      'x_workspace_download.py',
    ])
    assert.equal(
      await readFile(join(video, 'scripts/download_video.py'), 'utf8'),
      'scripts/download_video.py',
    )
  },
)

test(
  'prepare-release-web refuses linked dist files or a lock mismatch without replacing resources',
  linux,
  async t => {
    const { desktop, prepare, web } = await fixture(t)
    const privatePath = join(desktop, '.local/data/library.sqlite')
    const distLink = join(desktop, 'dist/private.sqlite')
    await symlink(privatePath, distLink)
    const linked = prepare()
    assert.equal(linked.status, 1)
    assert.match(linked.stderr, /private\.sqlite/)
    await rm(distLink)

    const lockPath = join(desktop, 'package-lock.json')
    const lock = JSON.parse(await readFile(lockPath, 'utf8'))
    lock.packages['node_modules/vite'].version = '8.0.0-does-not-match'
    await writeFile(lockPath, JSON.stringify(lock))
    const mismatch = prepare()
    assert.equal(mismatch.status, 1)
    assert.match(mismatch.stderr, /vite.*8\.0\.0-does-not-match/)
    assert.deepEqual(await readdir(web), ['.gitkeep'])
    assert.ok(!(await readdir(dirname(web))).some(name => name.startsWith('.web-')))
  },
)

function get(port, path, headers) {
  return new Promise((resolve, reject) => {
    const req = request({ hostname: '127.0.0.1', port, path, headers, timeout: 3_000 }, res => {
      res.setEncoding('utf8')
      let body = ''
      res.on('data', chunk => (body += chunk))
      res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, body }))
      res.on('error', reject)
    })
    req.on('error', reject)
    req.on('timeout', () => req.destroy(new Error('Vite preview HTTP timeout')))
    req.end()
  })
}

test(
  'release-web-server runs from relocated resources with CSP, no CORS or external config, and exits on EOF',
  linux,
  async t => {
    const { prepare, tmp, web, csp } = await fixture(t)
    const result = prepare()
    assert.equal(result.status, 0, result.stderr)
    const installed = join(tmp, 'installed web')
    const cwd = join(tmp, 'unrelated cwd')
    await rename(web, installed)
    await mkdir(cwd)
    for (const dir of [cwd, installed]) {
      await writeFile(
        join(dir, 'vite.config.mjs'),
        'throw new Error("unexpected Vite config load")\n',
      )
    }
    const child = spawn(process.execPath, [join(installed, 'server.mjs')], {
      cwd,
      env: {
        ...process.env,
        CI: 'true',
        XDG_CACHE_HOME: join(tmp, 'cache'),
        NODE_OPTIONS: '',
        NODE_PATH: '',
        VITE_DEV_PORT: 'not a port',
        __VITE_ADDITIONAL_SERVER_ALLOWED_HOSTS: 'external.example',
        NAPI_RS_FORCE_WASI: 'error',
      },
      stdio: ['pipe', 'pipe', 'pipe'],
    })
    let stdout = ''
    let stderr = ''
    child.stdout.setEncoding('utf8').on('data', chunk => (stdout += chunk))
    child.stderr.setEncoding('utf8').on('data', chunk => (stderr += chunk))
    const lines = createInterface({ input: child.stdout })
    const closed = once(child, 'close')
    t.after(() => child.kill())
    const line = await Promise.race([
      once(lines, 'line').then(([line]) => line),
      closed.then(() => assert.fail(`launcher exited before readiness: ${stderr}`)),
    ])
    const match = /^ready ([1-9][0-9]*)$/.exec(line)
    assert.ok(match, `unexpected readiness line: ${line}`)
    const port = Number(match[1])
    assert.ok(port <= 65535)

    for (const path of ['/', '/some/route']) {
      const page = await get(port, path, { Origin: 'http://127.0.0.1:5173' })
      assert.equal(page.status, 200)
      assert.equal(page.body, html)
      assert.equal(page.headers['content-security-policy'], csp)
      assert.deepEqual(
        csp
          .split(';')
          .map(directive => directive.trim())
          .filter(directive => directive.includes('twimg.com')),
        ['media-src blob: data: http://127.0.0.1:* https://video.twimg.com'],
      )
      assert.equal(page.headers['access-control-allow-origin'], undefined)
    }
    assert.equal((await get(port, '/assets/app.js')).body, asset)
    assert.equal((await get(port, '/', { Host: 'external.example' })).status, 403)
    assert.equal((await get(port, '/server.mjs', { Accept: 'text/javascript' })).status, 404)
    child.stdin.end()
    assert.deepEqual(await closed, [0, null])
    assert.equal(stdout, `ready ${port}\n`)
    assert.equal(stderr, '')
  },
)
