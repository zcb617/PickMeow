import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import {
  chmodSync,
  copyFileSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'

const cargoManifest = 'desktop/src-tauri/Cargo.toml'
const cargoLock = 'Cargo.lock'
const npmManifest = 'desktop/package.json'
const npmLock = 'desktop/package-lock.json'
const tauriConfig = 'desktop/src-tauri/tauri.conf.json'
const linuxConfig = 'desktop/src-tauri/tauri.linux.conf.json'
const version = '2.4.9'
const rustVersion = '0.3.3'
const { scripts } = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'))

function fixture(t) {
  const root = mkdtempSync(join(tmpdir(), 'desktop-version-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const cwd = join(root, 'desktop')
  mkdirSync(join(cwd, 'scripts'), { recursive: true })
  mkdirSync(join(cwd, 'src-tauri'))
  symlinkSync(
    fileURLToPath(new URL('../node_modules', import.meta.url)),
    join(cwd, 'node_modules'),
    'junction',
  )
  const copyScript = name =>
    copyFileSync(new URL(name, import.meta.url), join(cwd, 'scripts', name))
  copyScript('version.mjs')
  const read = path => readFileSync(join(root, path), 'utf8')
  const write = (path, text) => writeFileSync(join(root, path), text)
  const writeJson = (path, data) => write(path, JSON.stringify(data, null, 2) + '\n')
  const chmod = (path, mode) => chmodSync(join(root, path), mode)
  const env = { ...process.env }
  delete env.TAURI_CONFIG
  const run = (args, extraEnv, command = process.execPath) => {
    const result = spawnSync(command, args, {
      cwd,
      env: { ...env, ...extraEnv },
      encoding: 'utf8',
      shell: process.platform === 'win32' && command === 'npm',
    })
    if (result.error) throw result.error
    return result
  }
  const npmRun = (...args) =>
    process.env.npm_execpath
      ? run([process.env.npm_execpath, 'run', ...args])
      : run(['run', ...args], undefined, 'npm')
  const versionCommand = (command, extraEnv) => run(['scripts/version.mjs', command], extraEnv)
  const snapshot = () =>
    Object.fromEntries(
      [cargoManifest, cargoLock, npmManifest, npmLock].map(path => [path, read(path)]),
    )
  write(
    cargoManifest,
    `[package]\nname = "social-desktop"\nversion = "${rustVersion}" # internal\n\n[package.metadata]\nversion = "${version}"\n`,
  )
  write(
    cargoLock,
    `version = 4\n\n[[package]]\nname = "social-desktop"\nversion = "${rustVersion}"\n\n[[package]]\nname = "social-service"\nversion = "${version}"\n\n[[package]]\nname = "fixture-dependency"\nversion = "${version}"\nsource = "registry+https://example.test/index"\n`,
  )
  writeJson(npmManifest, {
    name: 'social-desktop',
    version,
    scripts: {
      'version:check': scripts['version:check'],
      'build:deb': scripts['build:deb'],
      tauri: 'echo bundle-ran',
    },
    dependencies: { 'fixture-dependency': version },
  })
  writeJson(npmLock, {
    name: 'social-desktop',
    version,
    lockfileVersion: 3,
    packages: {
      '': { name: 'social-desktop', version, dependencies: { 'fixture-dependency': version } },
      'node_modules/fixture-dependency': { version, integrity: 'fixture' },
    },
  })
  writeJson(tauriConfig, { version: '../package.json' })
  writeJson(linuxConfig, { bundle: { targets: ['deb'] } })
  return { read, write, writeJson, chmod, copyScript, versionCommand, run, npmRun, snapshot }
}

for (const [command, expected] of [
  ['patch', '2.4.10'],
  ['minor', '2.5.0'],
  ['major', '3.0.0'],
]) {
  test(`version:${command} 只更新产品清单与 npm 锁文件，Rust 文件不变`, t => {
    const { versionCommand, snapshot } = fixture(t)
    const before = snapshot()
    assert.equal(versionCommand('show').stdout.trim(), version)
    const result = versionCommand(command)
    assert.equal(result.status, 0, result.stderr)
    assert.equal(versionCommand('show').stdout.trim(), expected)
    assert.equal(versionCommand('check').status, 0)
    const after = snapshot()
    for (const path of [cargoManifest, cargoLock]) {
      assert.equal(after[path], before[path])
    }
    const expectedManifest = JSON.parse(before[npmManifest])
    expectedManifest.version = expected
    const expectedLock = JSON.parse(before[npmLock])
    expectedLock.version = expected
    expectedLock.packages[''].version = expected
    assert.deepEqual(JSON.parse(after[npmManifest]), expectedManifest)
    assert.deepEqual(JSON.parse(after[npmLock]), expectedLock)
  })
}

test('version:check 报告不合法版本、每处不一致和打包覆盖；失败升级不写入', t => {
  const { read, write, writeJson, versionCommand, snapshot } = fixture(t)
  const differs = '9.9.9'
  const cases = [
    [
      npmManifest,
      input => input.replace(version, '2.04.9'),
      /package\.json version.*2\.04\.9.*三段/,
    ],
    [
      cargoManifest,
      input => input.replace(rustVersion, differs),
      /package\.version.*9\.9\.9.*0\.3\.3/,
    ],
    [
      cargoLock,
      input => input.replace(rustVersion, differs),
      /social-desktop\.version.*9\.9\.9.*0\.3\.3/,
    ],
    [
      npmLock,
      input => input.replace(version, differs),
      /package-lock\.json version.*9\.9\.9.*2\.4\.9/,
    ],
    [
      npmLock,
      input => JSON.stringify({ ...JSON.parse(input), packages: { '': { version: differs } } }),
      /packages\[""\]\.version.*9\.9\.9.*2\.4\.9/,
    ],
    [
      tauriConfig,
      () => JSON.stringify({ version }),
      /tauri\.conf\.json version.*2\.4\.9.*期望.*package\.json/,
    ],
    [
      linuxConfig,
      () => JSON.stringify({ version: differs }),
      /tauri\.linux\.conf\.json version.*9\.9\.9.*期望不覆盖/,
    ],
  ]
  for (const [path, change, message] of cases) {
    const original = read(path)
    write(path, change(original))
    const before = snapshot()
    const checked = versionCommand('check')
    assert.equal(checked.status, 1, checked.stderr)
    assert.match(checked.stderr, message)
    assert.equal(versionCommand('patch').status, 1)
    assert.deepEqual(snapshot(), before)
    write(path, original)
  }
  writeJson(linuxConfig, { version: null })
  assert.equal(versionCommand('check').status, 1)
  writeJson(linuxConfig, {})
  const override = versionCommand('check', { TAURI_CONFIG: JSON.stringify({ version }) })
  assert.equal(override.status, 1)
  assert.match(override.stderr, /TAURI_CONFIG version.*期望不覆盖/)
})

test('最后一个版本文件只读时不会写入任何文件', { skip: process.getuid?.() === 0 }, t => {
  const { chmod, snapshot, versionCommand } = fixture(t)
  const before = snapshot()
  chmod(npmLock, 0o444)
  try {
    const result = versionCommand('patch')
    assert.equal(result.status, 1, result.stderr)
    assert.match(result.stderr, /package-lock\.json.*升版写入失败.*(?:EACCES|EPERM)/)
    assert.deepEqual(snapshot(), before)
  } finally {
    chmod(npmLock, 0o644)
  }
})

test('最后一次写入中断后恢复包括出错文件在内的两个原件', t => {
  const { run, write, snapshot, versionCommand } = fixture(t)
  const before = snapshot()
  write(
    'desktop/fail-write.mjs',
    `
    import fs from 'node:fs'
    import { syncBuiltinESMExports } from 'node:module'
    const { openSync, ftruncateSync } = fs
    let lastFile
    fs.openSync = (path, flags, ...args) => {
      const fd = openSync(path, flags, ...args)
      if (flags === 'r+' && String(path).endsWith('/package-lock.json')) lastFile = fd
      return fd
    }
    fs.ftruncateSync = (fd, length) => {
      if (fd === lastFile) {
        lastFile = undefined
        throw new Error('测试用写入中断')
      }
      return ftruncateSync(fd, length)
    }
    syncBuiltinESMExports()
  `,
  )
  const result = run(['--import', './fail-write.mjs', 'scripts/version.mjs', 'patch'])
  assert.equal(result.status, 1, result.stderr)
  assert.match(result.stderr, /package-lock\.json.*升版写入失败.*测试用写入中断/)
  assert.deepEqual(snapshot(), before)
  assert.equal(versionCommand('check').status, 0)
})

test('build:deb 重复执行不升版，并在版本校验失败时不启动打包', t => {
  const { npmRun, snapshot, write } = fixture(t)
  const build = () => npmRun('build:deb')
  const original = snapshot()
  for (let i = 0; i < 2; i++) {
    const result = build()
    assert.equal(result.status, 0, result.stderr)
    assert.match(result.stdout, /产品版本校验通过：2\.4\.9[\s\S]*bundle-ran/)
    assert.deepEqual(snapshot(), original)
  }
  write(npmLock, original[npmLock].replace(version, '9.9.9'))
  const rejected = build()
  assert.equal(rejected.status, 1)
  assert.match(rejected.stderr, /desktop\/package-lock\.json version/)
  assert.doesNotMatch(rejected.stdout, /bundle-ran/)
})

test(
  'build:deb 的真实 Linux 启动器拒绝合并后的额外版本配置',
  { skip: process.platform !== 'linux' },
  t => {
    const { read, write, writeJson, chmod, copyScript, npmRun, snapshot } = fixture(t)
    for (const name of ['rust-tools.mjs', 'linux-launch.mjs', 'dev-icon.mjs']) copyScript(name)
    const manifest = JSON.parse(read(npmManifest))
    manifest.scripts.tauri = scripts.tauri
    manifest.scripts['build:web'] = 'echo web-hook-ran'
    writeJson(npmManifest, manifest)
    write('desktop/src-tauri/fixture-runner', '#!/bin/sh\nprintf "cargo-runner-ran\\n"\n')
    chmod('desktop/src-tauri/fixture-runner', 0o755)
    write('desktop/extra.toml', 'version = "9.9.9"\n')
    const before = snapshot()
    const build = (...config) =>
      npmRun('build:deb', '--', '--no-bundle', '--runner', './fixture-runner', ...config)

    for (const extra of ['{"version":"9.9.9"}', 'extra.toml']) {
      const result = build('--config', extra)
      assert.equal(result.status, 1, result.stderr)
      assert.match(result.stdout, /产品版本校验通过：2\.4\.9/)
      assert.match(result.stderr, /合并配置 version.*9\.9\.9.*期望不覆盖/)
      assert.doesNotMatch(result.stdout, /web-hook-ran|cargo-runner-ran/)
    }

    const cleared = build('--config', 'extra.toml', '--config', '{"version":null}')
    assert.equal(cleared.status, 1)
    assert.match(cleared.stderr, /合并配置 version.*null.*期望不覆盖/)
    const allowed = build()
    assert.equal(allowed.status, 0, allowed.stderr)
    assert.match(allowed.stdout, /web-hook-ran[\s\S]*cargo-runner-ran/)
    assert.deepEqual(snapshot(), before)
  },
)
