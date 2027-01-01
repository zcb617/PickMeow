import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import {
  copyFileSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  utimesSync,
  writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'

function fixture(t) {
  const root = mkdtempSync(join(tmpdir(), 'desktop-hook-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const cwd = join(root, 'standalone')
  mkdirSync(join(cwd, '.githooks'), { recursive: true })

  const env = {
    ...process.env,
    HOME: join(root, 'home'),
    RUSTUP_HOME: process.env.RUSTUP_HOME || join(process.env.HOME, '.rustup'),
    TMPDIR: join(root, 'shared'),
  }
  mkdirSync(env.TMPDIR)
  for (const key of Object.keys(env)) {
    if (key.startsWith('GIT_')) delete env[key]
  }
  delete env.DESKTOP_STAGED_MIGRATIONS
  delete env.DESKTOP_STAGED_GIT_DIR
  delete env.MIGRATION_BASE

  const git = (...args) => execFileSync('git', args, { cwd, env })
  const write = (path, text) => writeFileSync(join(cwd, path), text)
  const hook = (name = 'pre-commit', status = 0) => {
    const run = spawnSync('sh', [join(cwd, '.githooks', name)], { cwd, env, encoding: 'utf8' })
    assert.equal(run.status, status, run.stdout + run.stderr)
    return run.stdout
  }
  const snapshotCache = () => {
    const input = git('rev-parse', '--absolute-git-dir').toString().trimEnd()
    const key = execFileSync('git', ['hash-object', '--stdin'], { cwd, env, input })
      .toString()
      .trim()
    return join(env.HOME, '.cache/social-desktop-pre-commit', key)
  }

  git('init', '-q', '-b', 'main')
  git('config', 'core.hooksPath', '/dev/null')
  git('config', 'user.name', 'test')
  git('config', 'user.email', 'test@example.org')

  for (const name of ['pre-commit', 'pre-merge-commit']) {
    copyFileSync(new URL(`../../.githooks/${name}`, import.meta.url), join(cwd, '.githooks', name))
  }

  for (const dir of ['node_modules', 'scripts', 'src', 'src-tauri/src']) {
    mkdirSync(join(cwd, 'desktop', dir), { recursive: true })
  }

  return { root, cwd, env, git, write, hook, snapshotCache }
}

test('清单、文档、工具脚本和源码目录中的非源码不触发统一检查', t => {
  const { cwd, git, write, hook } = fixture(t)
  for (const path of [
    'social-dao/build.rs',
    'desktop/scripts/check-migrations.mjs',
    'tools/arch-check/src/main.rs',
    'scripts/check.rs',
  ]) {
    mkdirSync(join(cwd, path, '..'), { recursive: true })
    write(path, '')
    git('add', path)
  }
  write('desktop/package.json', '{}')
  write('desktop/README.md', '')
  write('desktop/scripts/build.mjs', '')
  write('desktop/src/data.json', '{}')
  write('desktop/vite.config.ts', '')
  write('desktop/src-tauri/build.rs', '')
  git('add', 'desktop')
  assert.equal(hook(), '')
  assert.equal(hook('pre-merge-commit'), '')
})

test('根目录钩子检查暂存的 Shell 语法，并跳过 Markdown', t => {
  const { git, write, hook } = fixture(t)
  write('.githooks/README.md', 'if')
  write('.githooks/example', 'exit 0\n')
  git('add', '.githooks/README.md', '.githooks/example')
  write('.githooks/example', 'if')
  assert.equal(hook().trim(), 'pre-commit: sh -n .githooks/example')
  git('add', '.githooks/example')
  write('.githooks/example', 'exit 0\n')
  assert.equal(hook('pre-merge-commit', 123).trim(), 'pre-commit: sh -n .githooks/example')
})

test('提交检查只按暂存内容决定迁移专项，检查失败阻止提交', t => {
  const { cwd, git, write, hook, snapshotCache } = fixture(t)
  copyFileSync(new URL('check.mjs', import.meta.url), join(cwd, 'desktop/scripts/check.mjs'))

  // Exercise the actual hook and dispatcher without compiling a Rust project.
  const scripts = {
    check: 'node scripts/check.mjs',
    test: 'echo rust-tests',
    'version:check': 'echo version',
  }
  for (const name of ['arch', 'migrations', 'ipc', 'frontend', 'js-fmt', 'fmt', 'rust', 'clippy']) {
    scripts[`check:${name}`] = `echo ${name}`
  }
  scripts['check:ipc'] = "node -e \"process.exit(require('fs').existsSync('bad') ? 1 : 0)\""
  write('desktop/package.json', JSON.stringify({ scripts }))
  write('desktop/src/main.ts', '')

  const db = 'social-dao/src/db.rs'
  mkdirSync(join(cwd, 'social-dao/src'), { recursive: true })
  write(db, 'base')
  write('Cargo.toml', 'base')
  git('add', 'desktop', 'social-dao', 'Cargo.toml')
  git('commit', '-qm', 'base')

  git(
    'update-index',
    '--add',
    '--cacheinfo',
    `160000,${git('rev-parse', 'HEAD').toString().trim()},vendor/sample`,
  )
  assert.equal(hook(), '')

  write('Cargo.toml', 'new workspace')
  git('add', 'Cargo.toml')
  assert.equal(hook(), '')
  git('restore', '--staged', 'Cargo.toml')
  write('social-dao/src/lib.rs', 'library only')
  git('add', 'social-dao/src/lib.rs')
  assert.match(hook(), /数据库升级：跳过/)
  git('restore', '--staged', 'social-dao/src/lib.rs')

  const migration = 'social-dao/src/migrations/001_library.sql'
  mkdirSync(join(cwd, 'social-dao/src/migrations'))
  write(migration, 'SELECT 1;')
  git('add', migration)
  assert.match(hook(), /数据库升级：通过/)
  git('restore', '--staged', migration)

  write(db, 'unstaged')
  write('desktop/bad', '')
  write('desktop/src/Page.vue', '')
  git('add', 'desktop/src/Page.vue')

  const ordinary = hook()
  assert.match(ordinary, /数据库升级：跳过/)
  assert.match(ordinary, /产品版本：通过/)
  assert.match(ordinary, /Rust 测试：跳过/)
  assert.doesNotMatch(ordinary, /rust-tests/)
  assert.equal(ordinary.match(/：通过/g)?.length, 8)

  const cache = snapshotCache()
  const snapshot = join(cache, 'snapshot/desktop')
  const pkg = join(snapshot, 'package.json')
  utimesSync(pkg, 1000000000, 1000000000)
  assert.equal(readFileSync(join(snapshot, '..', db), 'utf8'), 'base')

  git('rm', '--cached', 'desktop/src/Page.vue')
  git('add', db, 'desktop/bad')
  write(db, 'base')
  rmSync(join(cwd, 'desktop/bad'))

  const merge = hook('pre-merge-commit', 1)
  assert.match(merge, /数据库升级：通过/)
  assert.match(merge, /前后端接口：未通过/)
  assert.match(merge, /Rust 测试：跳过/)
  assert.doesNotMatch(merge, /rust-tests/)
  assert.equal(statSync(pkg).mtimeMs, 1000000000000)
  assert.equal(readFileSync(join(snapshot, '..', db), 'utf8'), 'unstaged')
  assert.ok(!readdirSync(join(snapshot, 'src')).includes('Page.vue'))
  assert.deepEqual(readdirSync(cache).sort(), ['snapshot', 'snapshot.lock'])
  assert.ok(readdirSync(cwd).every(name => !name.includes('pre-commit')))
})

test('关联 worktree 的提交快照检查 main 与旧目录历史，缺少可信基准时失败', t => {
  const { root, cwd, env, git, write } = fixture(t)
  const migration = '001_library.sql'
  const initial = 'PRAGMA foreign_keys = ON; BEGIN; SELECT 1; PRAGMA user_version = 1; COMMIT;\n'
  const legacy = `social-dao/migrations/${migration}`
  const current = `social-dao/src/migrations/${migration}`
  git('commit', '-qm', 'no migrations', '--allow-empty')
  git('tag', 'no-migrations')
  mkdirSync(join(cwd, 'social-dao/migrations'), { recursive: true })
  write(legacy, initial)
  git('add', legacy)
  git('commit', '-qm', 'published migration')
  git('tag', 'legacy-migrations')
  mkdirSync(join(cwd, 'social-dao/src/migrations'), { recursive: true })
  git('mv', legacy, current)
  copyFileSync(
    new URL('check-migrations.mjs', import.meta.url),
    join(cwd, 'desktop/scripts/check-migrations.mjs'),
  )
  write(
    'desktop/package.json',
    JSON.stringify({ scripts: { check: 'node scripts/check-migrations.mjs' } }),
  )
  write('Cargo.toml', '')
  git('add', '.githooks', 'desktop', 'Cargo.toml')
  git('commit', '-qm', 'current migration location')

  const tree = join(root, 'linked worktree')
  git('worktree', 'add', '--quiet', '--detach', tree)
  mkdirSync(join(tree, 'desktop/node_modules'))
  const run = (cmd, args, expected, customEnv = {}) => {
    const result = spawnSync(cmd, args, {
      cwd: tree,
      env: { ...env, ...customEnv },
      encoding: 'utf8',
    })
    const output = result.stdout + result.stderr
    assert.equal(result.status, expected, output)
    return output
  }
  const direct = (base, status) =>
    run(process.execPath, ['desktop/scripts/check-migrations.mjs'], status, {
      MIGRATION_BASE: base,
    })
  writeFileSync(join(tree, current), initial.replaceAll('\n', '\r\n'))
  assert.match(direct('legacy-migrations', 0), /迁移静态检查通过：V1–V1/)
  writeFileSync(join(tree, current), initial)
  assert.match(direct('no-migrations', 1), /不含迁移，无法校验历史/)
  assert.match(direct('missing', 1), /rev-parse --verify/)

  const next = 'social-dao/src/migrations/002_append.sql'
  writeFileSync(join(tree, next), 'BEGIN IMMEDIATE; SELECT 2; PRAGMA user_version = 2; COMMIT;\n')
  run('git', ['add', next], 0)
  const commit = (status, customEnv = {}) =>
    run(
      'git',
      ['-c', 'core.hooksPath=.githooks', 'commit', '-m', 'append migration'],
      status,
      customEnv,
    )
  assert.match(commit(1, { HOME: cwd }), /暂存快照需要仓库外的用户缓存目录/)
  const modified = initial.replace('SELECT 1', 'SELECT 0')
  writeFileSync(join(tree, current), modified)
  assert.match(commit(0), /迁移静态检查通过：V1–V2/)
  run('git', ['add', current], 0)
  writeFileSync(join(tree, current), initial)
  assert.match(commit(1), /禁止改写已合入的迁移：social-dao\/src\/migrations\/001_library.sql/)
  assert.match(
    commit(1, { MIGRATION_BASE: 'legacy-migrations' }),
    /禁止改写已合入的迁移：social-dao\/migrations\/001_library.sql/,
  )
  run('git', ['restore', '--staged', current], 0)
  run('git', ['rm', current], 0)
  assert.match(commit(1), /ENOENT.*001_library.sql/)
})

test('真实 Cargo 在旧路径叠加未暂存 rustflags，提交快照只使用暂存配置', t => {
  const { cwd, env, git, write, hook } = fixture(t)
  delete env.RUSTFLAGS
  delete env.CARGO_ENCODED_RUSTFLAGS
  delete env.CARGO_BUILD_RUSTFLAGS
  env.CARGO_HOME = join(cwd, 'cargo-home')
  const manifest = '[package]\nname = "probe"\nversion = "0.1.0"\nedition = "2021"\n'
  const source = 'fn main() { println!("flags: {} {}", cfg!(staged), cfg!(unstaged)); }'
  const flags = name =>
    `[build]\nrustflags = ["--check-cfg=cfg(staged,unstaged)", "--cfg", "${name}"]\n`
  for (const prefix of ['', 'desktop/.local/pre-commit/app/']) {
    mkdirSync(join(cwd, prefix, '.cargo'), { recursive: true })
    mkdirSync(join(cwd, prefix, 'src'), { recursive: true })
    write(`${prefix}Cargo.toml`, manifest)
    write(`${prefix}src/main.rs`, source)
    write(`${prefix}.cargo/config.toml`, flags('staged'))
  }
  const scripts = { check: 'node probe.cjs && cargo run --quiet --offline --' }
  write('desktop/package.json', JSON.stringify({ scripts }))
  write('desktop/probe.cjs', `require('probe-dependency')`)
  write('desktop/src-tauri/src/main.rs', source)
  git('add', 'desktop/src-tauri/src/main.rs')
  git('add', '.cargo/config.toml', 'Cargo.toml', 'src', 'desktop/package.json', 'desktop/probe.cjs')
  write('desktop/node_modules/probe-dependency.js', '')
  write('.cargo/config.toml', flags('unstaged'))
  mkdirSync(join(env.TMPDIR, '.cargo'))
  writeFileSync(join(env.TMPDIR, '.cargo/config.toml'), flags('unstaged'))

  const old = execFileSync('cargo', ['run', '--quiet', '--offline'], {
    cwd: join(cwd, 'desktop/.local/pre-commit/app'),
    env: { ...env, CARGO_TARGET_DIR: join(cwd, 'old-target') },
    encoding: 'utf8',
  })
  assert.match(old, /flags: true true/)
  assert.match(hook(), /flags: true false/)
  assert.ok(statSync(join(cwd, 'desktop/.local/migration-target/debug/probe')).isFile())
})
