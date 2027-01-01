import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  renameSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { DatabaseSync } from 'node:sqlite'
import test from 'node:test'

function fixtureEnv(overrides) {
  const env = Object.fromEntries(
    Object.entries(process.env).filter(([name]) => !/^GIT_/i.test(name)),
  )
  return { ...env, GIT_CONFIG_GLOBAL: '/dev/null', GIT_CONFIG_NOSYSTEM: '1', ...overrides }
}

test('npm prepare 不会改写外层 Git 仓库的钩子配置', { skip: process.platform !== 'linux' }, t => {
  const parent = mkdtempSync(join(tmpdir(), 'desktop prepare '))
  t.after(() => rmSync(parent, { recursive: true, force: true }))
  const desktop = join(parent, 'app/desktop')
  mkdirSync(desktop, { recursive: true })
  const env = fixtureEnv()
  const git = (...args) => execFileSync('git', args, { cwd: parent, env, encoding: 'utf8' })
  git('init', '-b', 'main')
  git('config', '--local', 'core.hooksPath', 'parent-hooks')
  copyFileSync(new URL('../package.json', import.meta.url), join(desktop, 'package.json'))
  const parentGitDir = join(parent, '.git')
  for (const gitEnv of [
    {},
    {
      GIT_DIR: parentGitDir,
      GIT_COMMON_DIR: parentGitDir,
      GIT_CONFIG: join(parentGitDir, 'config'),
    },
  ]) {
    const result = spawnSync('npm', ['run', 'prepare'], {
      cwd: desktop,
      env: { ...env, ...gitEnv },
      encoding: 'utf8',
    })
    assert.equal(result.status, 0, result.stdout + result.stderr)
    assert.equal(git('config', '--local', '--get', 'core.hooksPath').trim(), 'parent-hooks')
  }
})

// Run the real hook with a local dependency and a synthetic, open WAL database.
test(
  'worktree add reuses the cached submodule, installs dependencies and isolates the daily library',
  { skip: process.platform !== 'linux' },
  t => {
    const tmp = mkdtempSync(join(tmpdir(), 'desktop worktree '))
    t.after(() => rmSync(tmp, { recursive: true, force: true }))
    const main = join(tmp, 'main')
    const tree = join(tmp, 'other tree')
    const desktop = join(tree, 'desktop')
    const source = join(tmp, 'local.socialworkspace.desktop')
    const target = join(desktop, '.local/data')
    const sshAttempt = join(tmp, 'ssh-attempt')
    const env = fixtureEnv({
      XDG_DATA_HOME: tmp,
      npm_config_offline: 'true',
      GIT_SSH_COMMAND: 'touch "$SSH_ATTEMPT"; exit 1',
      SSH_ATTEMPT: sshAttempt,
    })
    const run = (cwd, cmd, ...args) =>
      execFileSync(cmd, args, { cwd, env, stdio: 'pipe', encoding: 'utf8' })
    const git = (...args) => run(main, 'git', ...args)
    const db = (...args) => run(desktop, process.execPath, 'scripts/worktree-db.mjs', ...args)
    const media = '采集数据/X'
    const library = 'library.sqlite'
    for (const dir of ['.githooks', 'desktop/scripts', 'desktop/sample'])
      mkdirSync(join(main, dir), { recursive: true })
    mkdirSync(join(main, 'desktop/src-tauri'))
    for (const file of [
      '.githooks/post-checkout',
      'desktop/scripts/worktree-db.mjs',
      'desktop/src-tauri/tauri.conf.json',
    ]) {
      copyFileSync(resolve(import.meta.dirname, '../..', file), join(main, file))
    }
    chmodSync(join(main, '.githooks/post-checkout'), 0o755)
    const { scripts } = JSON.parse(readFileSync(join(import.meta.dirname, '../package.json')))
    writeFileSync(
      join(main, 'desktop/package.json'),
      JSON.stringify({ scripts, dependencies: { sample: 'file:sample' } }),
    )
    writeFileSync(join(main, 'desktop/sample/package.json'), '{"name":"sample","version":"1.0.0"}')
    run(join(main, 'desktop'), 'npm', 'install', '--package-lock-only', '--ignore-scripts')
    git('init', '-b', 'main')
    const skill = 'vendor/youtube-video-download-help-skill'
    const upstream = join(tmp, 'local skill source')
    run(tmp, 'git', 'init', '-b', 'main', upstream)
    writeFileSync(join(upstream, 'skill.txt'), 'fixture skill')
    run(upstream, 'git', 'add', 'skill.txt')
    run(
      upstream,
      'git',
      '-c',
      'user.email=test@example.org',
      '-c',
      'user.name=test',
      'commit',
      '-m',
      'skill',
    )
    git('-c', 'protocol.file.allow=always', 'submodule', 'add', upstream, skill)
    const url = 'ssh://example.invalid/fixture-skill'
    git('config', '-f', '.gitmodules', `submodule.${skill}.url`, url)
    git('submodule', 'sync', '--', skill)
    git('add', '.')
    git('-c', 'user.email=test@example.org', '-c', 'user.name=test', 'commit', '-m', 'fixture')
    run(join(main, 'desktop'), 'npm', 'run', 'prepare')
    assert.equal(git('config', '--local', '--get', 'core.hooksPath').trim(), '.githooks')
    const fresh = join(tmp, 'fresh')
    git('worktree', 'add', '--detach', fresh)
    assert.ok(existsSync(join(fresh, 'desktop/.local/data')))
    assert.ok(!existsSync(join(fresh, 'desktop/.local/data', library)))
    assert.equal(readFileSync(join(fresh, skill, 'skill.txt'), 'utf8'), 'fixture skill')
    assert.equal(run(join(fresh, skill), 'git', 'remote', 'get-url', 'origin').trim(), url)
    assert.notEqual(
      run(join(fresh, skill), 'git', 'rev-parse', '--absolute-git-dir'),
      run(join(main, skill), 'git', 'rev-parse', '--absolute-git-dir'),
    )
    assert.equal(readFileSync(join(main, skill, 'skill.txt'), 'utf8'), 'fixture skill')
    git('config', '--local', 'core.hooksPath', '/dev/null')
    run(join(fresh, 'desktop'), 'npm', 'run', 'prepare')
    assert.equal(git('config', '--local', '--get', 'core.hooksPath').trim(), '.githooks')
    const cache = join(main, '.git/modules', skill)
    renameSync(cache, `${cache}.hidden`)
    const noCache = join(tmp, 'no local cache')
    try {
      const result = spawnSync('git', ['worktree', 'add', '--detach', noCache], {
        cwd: main,
        env,
        encoding: 'utf8',
      })
      assert.equal(result.status, 0, result.stdout + result.stderr)
      assert.match(
        result.stderr,
        /git submodule update --init -- vendor\/youtube-video-download-help-skill/,
      )
      assert.ok(!existsSync(join(noCache, skill, 'skill.txt')))
      assert.ok(existsSync(join(noCache, 'desktop/.local/data')))
      assert.ok(!existsSync(sshAttempt))
    } finally {
      renameSync(`${cache}.hidden`, cache)
    }
    assert.throws(() => git('config', '--local', '--get', 'protocol.file.allow'))
    mkdirSync(join(source, media), { recursive: true })
    writeFileSync(join(source, media, 'image'), 'original')
    writeFileSync(join(source, 'browser.json'), '{}')
    const daily = new DatabaseSync(join(source, library))
    daily.exec('PRAGMA journal_mode=WAL; CREATE TABLE articles(archive_root TEXT)')
    daily.prepare('INSERT INTO articles VALUES (?), (?)').run(join(source, media), '/external/X')
    const mainDesktop = join(main, 'desktop')
    const mainTarget = join(mainDesktop, '.local/data')
    const mainDb = (...args) =>
      run(mainDesktop, process.execPath, 'scripts/worktree-db.mjs', ...args)
    assert.ok(mainDb('info').includes(`${main}（主工作区）`))
    assert.ok(mainDb('info').includes(join(mainTarget, library)))
    assert.throws(() => mainDb('reset'))
    mainDb('init')
    const mainSnapshot = new DatabaseSync(join(mainTarget, library), { readOnly: true })
    assert.deepEqual(
      mainSnapshot
        .prepare('SELECT archive_root FROM articles')
        .all()
        .map(row => row.archive_root),
      [join(mainTarget, media), '/external/X'],
    )
    mainSnapshot.close()
    mainDb('empty', '--yes')
    assert.ok(!existsSync(join(mainTarget, library)))
    assert.equal(readFileSync(join(source, media, 'image'), 'utf8'), 'original')
    git('worktree', 'add', '-b', 'feature', tree)
    assert.ok(existsSync(join(desktop, 'node_modules/sample/package.json')))
    assert.ok(!existsSync(join(target, 'browser.json')))
    assert.ok(db('info').includes(`${tree}（关联 worktree）`))
    assert.ok(db('info').includes(join(target, library)))
    const snapshot = new DatabaseSync(join(target, library), { readOnly: true })
    assert.deepEqual(
      snapshot
        .prepare('SELECT archive_root FROM articles')
        .all()
        .map(row => row.archive_root),
      [join(target, media), '/external/X'],
    )
    snapshot.close()
    assert.equal(readFileSync(join(target, media, 'image'), 'utf8'), 'original')
    writeFileSync(join(target, media, 'image'), 'local')
    assert.equal(readFileSync(join(source, media, 'image'), 'utf8'), 'original')
    db('init')
    assert.throws(() => db('reset'))
    assert.throws(() => db('empty'))
    const marker = join(desktop, 'node_modules/marker')
    writeFileSync(marker, '')
    run(tree, 'git', 'switch', '-c', 'another')
    assert.ok(existsSync(marker))
    const link = join(source, media, 'link')
    symlinkSync(tmp, link)
    assert.throws(() => db('reset', '--yes'))
    assert.equal(readFileSync(join(target, media, 'image'), 'utf8'), 'local')
    rmSync(link)
    db('reset', '--yes')
    assert.equal(readFileSync(join(target, media, 'image'), 'utf8'), 'original')
    db('empty', '--yes')
    assert.ok(!existsSync(join(target, media, 'image')))
    assert.equal(
      daily.prepare('SELECT archive_root FROM articles').get().archive_root,
      join(source, media),
    )
    daily.close()
    rmSync(target, { recursive: true, force: true })
    symlinkSync(source, target)
    assert.throws(() => db('empty', '--yes'))
    assert.ok(existsSync(join(source, library)))
  },
)
