import assert from 'node:assert/strict'
import { spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'
import { createHash } from 'node:crypto'
import {
  copyFile,
  lstat,
  mkdir,
  mkdtemp,
  readFile,
  readdir,
  readlink,
  realpath,
  rm,
  symlink,
  writeFile,
} from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import test from 'node:test'
import { registerDevIcon } from './dev-icon.mjs'
import { launchOptions } from './linux-launch.mjs'

const linuxOnly = { skip: process.platform !== 'linux' }
const template = 'resources/linux/social-desktop-dev.desktop'

async function fixture(t) {
  const tmp = await mkdtemp(join(tmpdir(), 'social dev icon '))
  t.after(() => rm(tmp, { recursive: true, force: true }))
  const homeDir = join(tmp, 'home')
  const xdgDataHome = join(tmp, 'xdg-data')
  const applications = join(xdgDataHome, 'applications')
  const worktree = async name => {
    const desktopDir = join(tmp, name, 'app/desktop')
    await mkdir(dirname(join(desktopDir, template)), { recursive: true })
    await copyFile(new URL(`../${template}`, import.meta.url), join(desktopDir, template))
    return { desktopDir, homeDir, xdgDataHome }
  }
  return { tmp, applications, worktree }
}

const idFor = path =>
  `social-desktop-dev-${createHash('sha256').update(path).digest('hex').slice(0, 12)}`

async function assertUnchanged(path, previous) {
  const current = await lstat(path, { bigint: true })
  assert.equal(current.ino, previous.ino)
  assert.equal(current.mtimeNs, previous.mtimeNs)
}

test(
  'registerDevIcon renders the Git template using the canonical workspace and is idempotent',
  linuxOnly,
  async t => {
    const { tmp, applications, worktree } = await fixture(t)
    const options = await worktree('工作区 @APP_ID@')
    const alias = join(tmp, 'workspace-alias')
    await symlink(options.desktopDir, alias)
    const root = await realpath(options.desktopDir)
    const { appId, generatedEntry, registration } = await registerDevIcon({
      ...options,
      desktopDir: `${alias}/`,
    })
    assert.equal(appId, idFor(root))
    assert.equal(generatedEntry, join(root, '.local', `${appId}.desktop`))
    assert.equal(registration, join(applications, `${appId}.desktop`))
    assert.equal(await readlink(registration), generatedEntry)
    assert.deepEqual(await readdir(applications), [`${appId}.desktop`])
    assert.deepEqual(await readdir(join(root, '.local')), [`${appId}.desktop`])
    const content = await readFile(generatedEntry, 'utf8')
    assert.ok(content.includes('[Desktop Entry]\nType=Application\nName=拾喵 (开发版)\n'))
    assert.ok(content.includes(`\nNoDisplay=true\nStartupWMClass=${appId}\n`))
    assert.ok(content.includes(`\nIcon=${root}/src-tauri/icons/icon-dev.png\nPath=${root}\n`))
    assert.ok(content.includes('\nExec=env "PATH='))
    assert.ok(content.endsWith('" npm run tauri dev\n'))

    const entryBefore = await lstat(generatedEntry, { bigint: true })
    const linkBefore = await lstat(registration, { bigint: true })
    assert.deepEqual(await registerDevIcon(options), { appId, generatedEntry, registration })
    await assertUnchanged(generatedEntry, entryBefore)
    await assertUnchanged(registration, linkBefore)

    await writeFile(
      join(root, template),
      (await readFile(join(root, template), 'utf8')).replace('拾喵', '示例'),
    )
    await registerDevIcon(options)
    assert.ok((await readFile(generatedEntry, 'utf8')).includes('\nName=示例 (开发版)\n'))
    await assertUnchanged(registration, linkBefore)
  },
)

test(
  'registerDevIcon keeps distinct worktrees and the legacy entry independent',
  linuxOnly,
  async t => {
    const { applications, worktree } = await fixture(t)
    await mkdir(applications, { recursive: true })
    const legacyEntry = join(applications, 'social-desktop.desktop')
    await writeFile(legacyEntry, 'legacy entry')
    const main = await worktree('main')
    const other = await worktree('other worktree')
    const [first, concurrent, second] = await Promise.all([
      registerDevIcon(main),
      registerDevIcon(main),
      registerDevIcon(other),
    ])
    assert.deepEqual(first, concurrent)
    assert.notEqual(first.appId, second.appId)
    for (const { generatedEntry, registration } of [first, second]) {
      assert.equal(await readlink(registration), generatedEntry)
    }
    assert.equal(await readFile(legacyEntry, 'utf8'), 'legacy entry')
    assert.deepEqual((await readdir(applications)).sort(), [
      ...[first.appId, second.appId].sort().map(id => `${id}.desktop`),
      'social-desktop.desktop',
    ])
  },
)

test(
  'registerDevIcon regenerates the target of its own dangling link in place',
  linuxOnly,
  async t => {
    const { worktree } = await fixture(t)
    const options = await worktree('worktree')
    const registration = await registerDevIcon(options)
    const before = await lstat(registration.registration, { bigint: true })
    const original = await readFile(registration.generatedEntry, 'utf8')
    await rm(registration.generatedEntry)
    assert.deepEqual(await registerDevIcon(options), registration)
    assert.equal(await readFile(registration.generatedEntry, 'utf8'), original)
    await assertUnchanged(registration.registration, before)
  },
)

test(
  'registerDevIcon preserves conflicting XDG files, directories, and foreign links',
  linuxOnly,
  async t => {
    const { tmp, applications, worktree } = await fixture(t)
    await mkdir(applications, { recursive: true })
    const target = join(tmp, 'foreign-entry')
    await writeFile(target, 'unrelated content')
    const danglingTarget = join(tmp, 'missing-entry')
    for (const [name, create] of [
      ['file', path => writeFile(path, 'keep me')],
      ['directory', path => mkdir(path)],
      ['link', path => symlink(target, path)],
      ['dangling link', path => symlink(danglingTarget, path)],
    ]) {
      const options = await worktree(name)
      const registration = join(
        applications,
        `${idFor(await realpath(options.desktopDir))}.desktop`,
      )
      await create(registration)
      const before = await lstat(registration, { bigint: true })
      await assert.rejects(registerDevIcon(options), /注册路径已被占用/)
      await assertUnchanged(registration, before)
      await assert.rejects(lstat(join(options.desktopDir, '.local')), { code: 'ENOENT' })
    }
    assert.equal(await readFile(target, 'utf8'), 'unrelated content')
    await assert.rejects(lstat(danglingTarget), { code: 'ENOENT' })
  },
)

test(
  'registerDevIcon neither follows a generated-entry symlink nor overwrites an unowned file',
  linuxOnly,
  async t => {
    const { tmp, applications, worktree } = await fixture(t)
    const options = await worktree('worktree')
    const local = join(options.desktopDir, '.local')
    const entry = join(local, `${idFor(await realpath(options.desktopDir))}.desktop`)
    const target = join(tmp, 'foreign file')
    await mkdir(local)
    await writeFile(target, 'keep me')
    await symlink(target, entry)
    await assert.rejects(registerDevIcon(options), /生成路径已被占用/)
    assert.equal(await readlink(entry), target)
    assert.equal(await readFile(target, 'utf8'), 'keep me')
    await rm(entry)
    await writeFile(entry, 'not generated')
    await assert.rejects(registerDevIcon(options), /生成路径已被占用/)
    assert.equal(await readFile(entry, 'utf8'), 'not generated')
    await assert.rejects(lstat(applications), { code: 'ENOENT' })
  },
)

test('registerDevIcon refuses redirected output directories', linuxOnly, async t => {
  const { tmp, applications, worktree } = await fixture(t)
  const options = await worktree('worktree')
  const local = join(options.desktopDir, '.local')
  const outside = join(tmp, 'unrelated directory')
  await mkdir(outside)
  await symlink(outside, local)
  await assert.rejects(registerDevIcon(options), /注册目录不是普通目录/)
  assert.deepEqual(await readdir(outside), [])
  await assert.rejects(lstat(applications), { code: 'ENOENT' })

  await rm(local)
  await mkdir(dirname(applications))
  await symlink(outside, applications)
  await assert.rejects(registerDevIcon(options), /注册目录不是普通目录/)
  assert.deepEqual(await readdir(outside), [])
})

test(
  'registerDevIcon ignores relative XDG_DATA_HOME and escapes desktop path values',
  linuxOnly,
  async t => {
    const { worktree } = await fixture(t)
    const options = await worktree('space \\ % $ "')
    const { generatedEntry, registration } = await registerDevIcon({
      ...options,
      xdgDataHome: 'relative',
    })
    assert.equal(dirname(registration), join(options.homeDir, '.local/share/applications'))
    const escaped = (await realpath(options.desktopDir)).replaceAll('\\', '\\\\')
    const content = await readFile(generatedEntry, 'utf8')
    assert.ok(content.includes(`\nIcon=${escaped}/src-tauri/icons/icon-dev.png\nPath=${escaped}\n`))
  },
)

async function launcher(t) {
  const { applications, worktree } = await fixture(t)
  const { desktopDir, homeDir, xdgDataHome } = await worktree('worktree')
  const cliDir = join(desktopDir, 'node_modules/@tauri-apps/cli')
  await mkdir(join(desktopDir, 'scripts'))
  await mkdir(join(desktopDir, 'src-tauri'))
  await mkdir(cliDir, { recursive: true })
  for (const script of ['rust-tools.mjs', 'dev-icon.mjs', 'linux-launch.mjs']) {
    await copyFile(new URL(script, import.meta.url), join(desktopDir, 'scripts', script))
  }
  for (const name of ['vite', 'json5', 'smol-toml']) {
    await symlink(
      fileURLToPath(new URL(`../node_modules/${name}`, import.meta.url)),
      join(desktopDir, 'node_modules', name),
    )
  }
  for (const name of ['tauri.conf.json', 'tauri.linux.conf.json']) {
    await copyFile(
      new URL(`../src-tauri/${name}`, import.meta.url),
      join(desktopDir, 'src-tauri', name),
    )
  }
  await writeFile(join(cliDir, 'tauri.js'), 'console.log(JSON.stringify(process.argv.slice(2)))')
  await writeFile(join(desktopDir, 'npm'), '#!/bin/sh\necho npm "$@"\nexit "${BUILD_EXIT:-0}"\n', {
    mode: 0o755,
  })
  await writeFile(
    join(desktopDir, 'cargo'),
    `#!/usr/bin/env node
console.log(JSON.stringify({args:process.argv.slice(2),pid:process.pid,url:process.env.SOCIAL_DEV_URL,port:process.env.VITE_DEV_PORT,appId:process.env.SOCIAL_DEV_APP_ID,config:process.env.TAURI_CONFIG}))
if(process.env.WAIT) setInterval(()=>{},1000)
else process.exitCode=Number(process.env.CARGO_EXIT || 0)
`,
    { mode: 0o755 },
  )
  const env = {
    ...process.env,
    HOME: homeDir,
    XDG_DATA_HOME: xdgDataHome,
    PATH: `${desktopDir}:${process.env.PATH}`,
    SOCIAL_DEV_URL: 'stale',
  }
  delete env.SOCIAL_DEV_APP_ID
  const launch = (args, extra = {}) => {
    const result = spawnSync(process.execPath, ['scripts/rust-tools.mjs', ...args], {
      cwd: desktopDir,
      env: { ...env, ...extra },
      encoding: 'utf8',
      timeout: 15000,
    })
    assert.ifError(result.error)
    return result
  }
  return { applications, desktopDir, env, launch }
}

test(
  'rust-tools registers only real Linux dev invocations, warning without blocking on conflicts',
  linuxOnly,
  async t => {
    const { applications, desktopDir, launch } = await launcher(t)
    assert.deepEqual(JSON.parse(launch(['tauri', 'dev', '--help']).stdout), ['dev', '--help'])
    await assert.rejects(lstat(applications), { code: 'ENOENT' })
    const dev = () => {
      const result = launch(['tauri', 'dev', '--no-watch'])
      assert.equal(result.status, 0, result.stderr)
      return result
    }
    const cargo = result => JSON.parse(result.stdout.trimEnd().split('\n').at(-1))
    const registered = cargo(dev())
    assert.equal(registered.appId, undefined)
    assert.deepEqual(registered.args, ['run', '--bin', 'social-desktop', '--', '--runtime=dev'])
    assert.ok(Number(registered.port) > 0)
    assert.equal(registered.url, `http://127.0.0.1:${registered.port}`)
    const appId = idFor(await realpath(desktopDir))
    const link = join(applications, `${appId}.desktop`)
    assert.equal(await readlink(link), join(desktopDir, '.local', `${appId}.desktop`))
    await rm(link)
    await writeFile(link, 'conflict')
    const result = dev()
    assert.match(result.stderr, /无法注册 Linux 开发图标.*注册路径已被占用/)
    assert.equal(cargo(result).args[0], 'run')
    assert.equal(await readFile(link, 'utf8'), 'conflict')
  },
)

test(
  'Linux dev restarts Cargo, keeps Vite, and stops both on interrupt',
  { ...linuxOnly, timeout: 20000 },
  async t => {
    const { desktopDir, env } = await launcher(t)
    const source = join(desktopDir, 'src-tauri/build.rs')
    await writeFile(source, '')
    const child = spawn(process.execPath, ['scripts/rust-tools.mjs', 'tauri', 'dev'], {
      cwd: desktopDir,
      env: { ...env, WAIT: '1' },
      stdio: ['ignore', 'pipe', 'inherit'],
    })
    t.after(() => child.kill('SIGTERM'))
    const closed = once(child, 'close')
    const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]()
    async function nextRun() {
      for (;;) {
        const { value, done } = await lines.next()
        assert.ok(!done, 'dev exited before Cargo launch')
        if (value.startsWith('{')) return JSON.parse(value)
      }
    }
    const first = await nextRun()
    await writeFile(source, 'fn main() {}')
    const second = await nextRun()
    assert.equal(first.url, second.url)
    assert.notEqual(first.pid, second.pid)
    assert.throws(() => process.kill(first.pid, 0), { code: 'ESRCH' })
    assert.ok((await fetch(second.url + '/@vite/client')).ok)
    child.kill('SIGINT')
    await closed
    assert.throws(() => process.kill(second.pid, 0), { code: 'ESRCH' })
    await assert.rejects(fetch(second.url))
  },
)

test(
  'Linux static server flags leave dynamic Vite intact and --runner selects the executable',
  linuxOnly,
  async t => {
    const { launch, desktopDir } = await launcher(t)
    await writeFile(join(desktopDir, 'runner'), '#!/bin/sh\necho runner\nexec cargo "$@"\n', {
      mode: 0o755,
    })
    const result = launch([
      'tauri',
      'dev',
      '--port',
      '0',
      '--no-dev-server',
      '--runner',
      'runner',
      '--no-watch',
    ])
    assert.equal(result.status, 0, result.stderr)
    assert.match(result.stdout, /\nrunner\n/)
    const dev = JSON.parse(result.stdout.trim().split('\n').at(-1))
    assert.ok(Number(dev.port) > 0)
    assert.equal(dev.url, `http://127.0.0.1:${dev.port}`)
    assert.throws(() => launchOptions(['dev', '--port', '65536']), /--port/)
    const build = launch(['tauri', 'build', '-r', 'runner', '--bundles', 'deb'])
    assert.equal(build.status, 0, build.stderr)
    assert.match(build.stdout, /\nrunner\n/)
    assert.deepEqual(JSON.parse(build.stdout.trim().split('\n').at(-1)), [
      'bundle',
      '--bundles',
      'deb',
    ])
  },
)

test(
  'Linux merges JSON5, TOML and inline config in order; only the final build hook runs',
  linuxOnly,
  async t => {
    const { launch, desktopDir } = await launcher(t)
    await writeFile(
      join(desktopDir, 'first.json5'),
      `{ build: { beforeBuildCommand: 'exit 42', features: ['first'] }, bundle: { publisher: 'fixture' } }`,
    )
    await writeFile(
      join(desktopDir, 'second.toml'),
      `[build]\nfeatures = ["second"]\n[build.beforeBuildCommand]\ncwd = "."\nscript = "exit 43"`,
    )
    const args = ['tauri', 'build', '--debug', '-c', 'first.json5', '--config', 'second.toml']
    const last = JSON.stringify({
      build: { beforeBuildCommand: { script: 'echo hook:$TAURI_ENV_DEBUG; pwd' } },
    })
    const result = launch([...args, '--config', last])
    assert.equal(result.status, 0, result.stderr)
    const [hook, cwd, rust, bundle, ...other] = result.stdout.trim().split('\n')
    assert.equal(hook, 'hook:true')
    assert.equal(cwd, join(desktopDir, 'src-tauri'))
    const command = JSON.parse(rust)
    assert.equal(JSON.parse(command.config).bundle.publisher, 'fixture')
    assert.deepEqual(command.args, ['build', '--features', 'second', '--bin', 'social-desktop'])
    assert.deepEqual(JSON.parse(bundle), ['bundle', ...args.slice(2), '--config', last])
    assert.deepEqual(other, [])
    const failure = launch(args)
    assert.equal(failure.status, 43)
    assert.equal(failure.stdout, '')
    const disabled = launch([
      ...args,
      '-c',
      '{"build":{"beforeBuildCommand":null},"bundle":{"active":false}}',
    ])
    assert.equal(disabled.status, 0, disabled.stderr)
    assert.equal(JSON.parse(JSON.parse(disabled.stdout).config).build.beforeBuildCommand, null)
  },
)

test('Linux dev keeps Cargo and app arguments separate even in release mode', () => {
  assert.deepEqual(launchOptions(['dev', '--release', '--', '--locked', '--', '--example']).cargo, [
    'run',
    '--bin',
    'social-desktop',
    '--release',
    '--locked',
    '--',
    '--example',
    '--runtime=dev',
  ])
})

test(
  'Linux build checks frontend before Cargo and bundles only successful builds',
  linuxOnly,
  async t => {
    const { applications, launch } = await launcher(t)
    const build = ['tauri', 'build', '--bundles', 'deb']
    const result = launch(build)
    assert.equal(result.status, 0, result.stderr)
    const [web, release, bundle] = result.stdout.trim().split('\n')
    assert.equal(web, 'npm run build')
    assert.deepEqual(JSON.parse(release).args, ['build', '--bin', 'social-desktop', '--release'])
    assert.equal(JSON.parse(release).url, undefined)
    assert.deepEqual(JSON.parse(bundle), ['bundle', '--bundles', 'deb'])
    const debug = launch(['tauri', 'build', '--debug', '--no-bundle', '--', '--locked'])
    assert.equal(debug.status, 0, debug.stderr)
    assert.deepEqual(JSON.parse(debug.stdout.trim().split('\n').at(-1)).args, [
      'build',
      '--bin',
      'social-desktop',
      '--locked',
    ])
    const verbose = launch(['tauri', '-v', 'build', '--features', 'one', 'two'])
    assert.equal(verbose.status, 0, verbose.stderr)
    const [, binary, packages] = verbose.stdout.trim().split('\n')
    assert.deepEqual(JSON.parse(binary).args.slice(-3), ['--features', 'one,two', '-v'])
    assert.deepEqual(JSON.parse(packages), ['bundle', '-v', '--features', 'one', 'two'])
    const failed = launch(build, { BUILD_EXIT: '7' })
    assert.equal(failed.status, 7)
    assert.equal(failed.stdout, 'npm run build\n')
    const rustFailed = launch(build, { CARGO_EXIT: '9' })
    assert.equal(rustFailed.status, 9)
    assert.doesNotMatch(rustFailed.stdout, /bundle/)
    const direct = launch(['cargo', 'test', '--workspace'])
    assert.deepEqual(JSON.parse(direct.stdout).args, ['test', '--workspace'])
    await assert.rejects(lstat(applications), { code: 'ENOENT' })
  },
)
