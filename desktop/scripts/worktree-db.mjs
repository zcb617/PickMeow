import { execFileSync } from 'node:child_process'
import {
  copyFileSync,
  lstatSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmdirSync,
  rmSync,
} from 'node:fs'
import { homedir } from 'node:os'
import { dirname, isAbsolute, join, relative, sep } from 'node:path'
import { fileURLToPath } from 'node:url'

const databaseName = 'library.sqlite'
const databaseFiles = ['', '-wal', '-shm', '-journal'].map(suffix => databaseName + suffix)
const archiveParent = '采集数据'
const archiveName = 'X'
const archive = data => join(data, archiveParent, archiveName)
const canonical = realpathSync.native

function entry(path, type) {
  const stat = lstatSync(path, { throwIfNoEntry: false })
  if (!stat) return undefined
  const ordinary = type === 'dir' ? stat.isDirectory() : stat.isFile() && stat.nlink === 1
  if (!ordinary || stat.isSymbolicLink()) {
    throw new Error(`拒绝链接或非普通${type === 'dir' ? '目录' : '文件'}：${path}`)
  }
  return stat
}

function workspace() {
  const script = fileURLToPath(import.meta.url)
  const root = canonical(dirname(dirname(dirname(script))))
  const env = Object.fromEntries(
    Object.entries(process.env).filter(([name]) => !/^GIT_/i.test(name)),
  )
  const git = (...args) =>
    execFileSync('git', ['-C', root, ...args], { env, encoding: 'utf8' }).replace(/\r?\n$/, '')
  if (relative(root, canonical(git('rev-parse', '--show-toplevel'))) !== '') {
    throw new Error('脚本不在 Git 工作区预期位置。')
  }
  const dotGit = lstatSync(join(root, '.git'), { throwIfNoEntry: false })
  const gitDir = canonical(git('rev-parse', '--absolute-git-dir'))
  const commonDir = canonical(git('rev-parse', '--path-format=absolute', '--git-common-dir'))
  const linked = Boolean(
    dotGit?.isFile() &&
    relative(commonDir, gitDir) !== '' &&
    git('worktree', 'list', '--porcelain', '-z')
      .split('\0')
      .some(
        field =>
          field.startsWith('worktree ') && relative(root, field.slice('worktree '.length)) === '',
      ),
  )
  return { root, linked }
}

function dailyData(desktop) {
  const { identifier } = JSON.parse(
    readFileSync(join(desktop, 'src-tauri', 'tauri.conf.json'), 'utf8'),
  )
  let base
  if (process.platform === 'win32') {
    // Tauri uses the LocalApplicationData known folder, including redirection.
    base = execFileSync(
      'powershell.exe',
      [
        '-NoProfile',
        '-NonInteractive',
        '-Command',
        '[Console]::OutputEncoding = [Text.Encoding]::UTF8; [Environment]::GetFolderPath("LocalApplicationData")',
      ],
      { encoding: 'utf8', windowsHide: true },
    ).trim()
  } else if (process.platform === 'darwin') {
    base = join(homedir(), 'Library', 'Application Support')
  } else {
    const xdg = process.env.XDG_DATA_HOME
    base = xdg && isAbsolute(xdg) ? xdg : join(homedir(), '.local', 'share')
  }
  if (
    !isAbsolute(base) ||
    typeof identifier !== 'string' ||
    !/^[a-z0-9][a-z0-9.-]*$/i.test(identifier)
  ) {
    throw new Error('无法定位 Tauri 系统应用数据目录。')
  }
  return join(base, identifier)
}

// Resolve existing ancestors too, so a redirected daily data directory cannot alias the target.
function canonicalIfMissing(path) {
  if (lstatSync(path, { throwIfNoEntry: false })) return canonical(path)
  const parent = dirname(path)
  if (parent === path) throw new Error(`来源所在卷不可用：${path}`)
  return join(canonicalIfMissing(parent), relative(parent, path))
}

function contains(parent, child) {
  const suffix = relative(parent, child)
  return suffix === '' || (!isAbsolute(suffix) && suffix !== '..' && !suffix.startsWith(`..${sep}`))
}

function copyArchive(from, to) {
  entry(from, 'dir')
  mkdirSync(to)
  for (const name of readdirSync(from)) {
    const src = join(from, name)
    const dest = join(to, name)
    if (lstatSync(src).isDirectory()) copyArchive(src, dest)
    else if (entry(src, 'file')) copyFileSync(src, dest)
    else throw new Error(`复制期间源归档已变化：${src}`)
  }
}

function archiveKey(path) {
  if (process.platform !== 'win32') return path.replace(/\/+$/, '')
  return path
    .replaceAll('/', '\\')
    .replace(/^\\\\\?\\UNC\\/i, '\\\\')
    .replace(/^\\\\\?\\/, '')
    .replace(/\\+$/, '')
    .toLowerCase()
}

async function stageSnapshot(source, sourceReal, target, stage) {
  const { backup, DatabaseSync } = await import('node:sqlite')
  for (const name of databaseFiles) entry(join(source, name), 'file')
  // Keep SQLite's normal locking so an online WAL snapshot includes committed changes.
  const sourceDb = new DatabaseSync(join(source, databaseName), { readOnly: true })
  const stagedDb = join(stage, databaseName)
  try {
    await backup(sourceDb, stagedDb)
  } finally {
    sourceDb.close()
  }

  entry(join(source, archiveParent), 'dir')
  const sourceArchive = archive(source)
  if (entry(sourceArchive, 'dir')) copyArchive(sourceArchive, join(stage, archiveName))

  const db = new DatabaseSync(stagedDb)
  try {
    db.exec('PRAGMA journal_mode = DELETE')
    if (
      db.prepare("SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'articles'").get()
    ) {
      const managed = new Set([archiveKey(sourceArchive), archiveKey(archive(sourceReal))])
      const update = db.prepare(
        'UPDATE articles SET archive_root = ? WHERE archive_root = ? COLLATE BINARY',
      )
      db.exec('BEGIN')
      for (const { archive_root: root } of db
        .prepare('SELECT DISTINCT archive_root COLLATE BINARY AS archive_root FROM articles')
        .all()) {
        if (typeof root === 'string' && managed.has(archiveKey(root)))
          update.run(archive(target), root)
      }
      db.exec('COMMIT')
    }
    const check = db.prepare('PRAGMA integrity_check').all()
    if (check.length !== 1 || check[0].integrity_check !== 'ok') {
      throw new Error(`备份库完整性检查失败：${check[0]?.integrity_check ?? '无结果'}`)
    }
  } finally {
    db.close()
  }
}

function targetEntries(data) {
  entry(data, 'dir')
  entry(join(data, archiveParent), 'dir')
  const files = databaseFiles.map(name => {
    const path = join(data, name)
    return { name, path, stat: entry(path, 'file') }
  })
  const path = archive(data)
  return [...files, { name: archiveName, path, stat: entry(path, 'dir') }]
}

function publish(data, stage, previous, replaced) {
  const moves = []
  const created = []
  const move = (from, to) => {
    renameSync(from, to)
    moves.push([from, to])
  }
  const ensure = path => {
    if (!entry(path, 'dir')) {
      mkdirSync(path, { mode: 0o700 })
      created.push(path)
    }
  }
  try {
    ensure(data)
    if (entry(join(stage, archiveName), 'dir')) ensure(join(data, archiveParent))
    // Retire the old library and publish the new DB last, after its archive is in place.
    for (const { name, path, stat } of replaced) if (stat) move(path, join(previous, name))
    if (entry(join(stage, archiveName), 'dir')) move(join(stage, archiveName), archive(data))
    if (entry(join(stage, databaseName), 'file'))
      move(join(stage, databaseName), join(data, databaseName))
  } catch (error) {
    const failures = []
    for (const [from, to] of moves.reverse()) {
      try {
        renameSync(to, from)
      } catch (failure) {
        failures.push(failure)
      }
    }
    for (const path of created.reverse()) {
      try {
        rmdirSync(path)
      } catch (failure) {
        failures.push(failure)
      }
    }
    if (failures.length) throw new AggregateError([error, ...failures], '发布失败且未能完全恢复')
    throw error
  }
}

async function main() {
  const [command, ...flags] = process.argv.slice(2)
  const destructive = command === 'reset' || command === 'empty'
  if (
    !['init', 'reset', 'empty', 'info'].includes(command) ||
    (destructive ? flags.length !== 1 || flags[0] !== '--yes' : flags.length !== 0)
  ) {
    throw new Error(
      '用法：node scripts/worktree-db.mjs init | info | reset --yes | empty --yes。写入前请先关闭目标工作区的桌面应用。',
    )
  }
  const [major, minor] = process.versions.node.split('.').map(Number)
  if (major < 24 && !(major === 22 && minor >= 16))
    throw new Error('需要 Node.js 22.16+（22.x）或 24+。')
  const { root, linked } = workspace()
  const desktop = join(root, 'desktop')
  const local = join(desktop, '.local')
  const target = join(local, 'data')
  const lock = join(local, 'worktree-db.lock')
  const targetDb = join(target, databaseName)
  entry(desktop, 'dir')
  entry(local, 'dir')
  entry(target, 'dir')
  const targetStat = entry(targetDb, 'file')
  if (command === 'init' && targetStat) {
    console.log(`目标库已存在，跳过：${targetDb}`)
    return
  }
  const source = dailyData(desktop)
  const sourceDb = join(source, databaseName)
  if (command === 'info') {
    const size = stat => (stat ? `${stat.size} 字节` : '不存在')
    const kind = linked ? '关联 worktree' : '主工作区'
    console.log(
      `工作区：${root}（${kind}）\n` +
        `正式版来源库：${sourceDb}（${size(entry(sourceDb, 'file'))}）\n` +
        `当前开发库：${targetDb}（${size(targetStat)}）\n` +
        `自有归档：${archive(source)} → ${archive(target)}`,
    )
    return
  }

  const sourceReal = canonicalIfMissing(source)
  for (const path of [target, lock]) {
    if (contains(sourceReal, path) || contains(path, sourceReal))
      throw new Error('来源目录与目标或暂存目录重叠，拒绝写入。')
  }
  console.error('请确认已关闭目标工作区的桌面应用，不要在操作完成前启动。')
  const snapshot = command !== 'empty' && Boolean(entry(sourceDb, 'file'))
  if (command === 'reset' && !snapshot)
    throw new Error(`来源数据库不存在，目标未改动：${sourceDb}。如需清空，请使用 empty --yes。`)
  if (!entry(local, 'dir')) mkdirSync(local)
  try {
    mkdirSync(lock, { mode: 0o700 })
  } catch (error) {
    if (error.code === 'EEXIST')
      throw new Error(`另有操作进行中或上次操作未完成，请先检查：${lock}`)
    throw error
  }
  let keepLock = false
  try {
    const replaced = targetEntries(target)
    if (command === 'init' && replaced.some(({ stat }) => stat)) {
      if (replaced.some(({ name, stat }) => name === databaseName && stat)) {
        console.log(`目标库已存在，跳过：${targetDb}`)
        return
      }
      throw new Error(
        '目标已有归档或 SQLite 附属文件，未覆盖；请检查，或使用 reset --yes / empty --yes。',
      )
    }
    const stage = join(lock, 'new')
    const previous = join(lock, 'old')
    mkdirSync(stage)
    mkdirSync(previous)
    if (snapshot) await stageSnapshot(source, sourceReal, target, stage)
    // Preflight again after the asynchronous backup; do not overwrite data changed in the meantime.
    entry(desktop, 'dir')
    entry(local, 'dir')
    const current = targetEntries(target)
    if (
      current.some(({ stat }, index) => {
        const before = replaced[index].stat
        return ['dev', 'ino', 'size', 'mtimeMs'].some(key => before?.[key] !== stat?.[key])
      })
    ) {
      throw new Error('准备期间目标内容已变化，未替换；请关闭应用后重试。')
    }
    try {
      publish(target, stage, previous, current)
    } catch (error) {
      if (error instanceof AggregateError) {
        keepLock = true
        throw new Error(
          `${error.message}，请在应用关闭时从 ${previous} 检查和恢复：${error.errors.map(item => item.message).join('；')}`,
        )
      }
      throw error
    }
    console.log(
      snapshot
        ? `已准备目标库：${targetDb}`
        : `已准备数据目录：${target}（数据库将在应用首次启动时创建）`,
    )
  } finally {
    if (!keepLock) {
      try {
        entry(local, 'dir')
        rmSync(lock, { recursive: true, force: true })
      } catch (error) {
        console.error(`未能清理暂存目录 ${lock}：${error.message}`)
      }
    }
  }
}

main().catch(error => {
  console.error(`worktree-db: ${error.message}`)
  process.exitCode = 1
})
