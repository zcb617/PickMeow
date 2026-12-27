import { execFileSync } from 'node:child_process'
import { readFileSync, readdirSync } from 'node:fs'
import { basename, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const prefixes = ['social-dao/src/migrations/', 'social-dao/migrations/']
const directory = fileURLToPath(new URL(`../../${prefixes[0]}`, import.meta.url))
// The staged snapshot is not a Git worktree; read history from the original Git directory.
const gitDir =
  process.env.DESKTOP_STAGED_GIT_DIR ?? fileURLToPath(new URL('../../.git', import.meta.url))
const git = (...args) => execFileSync('git', [`--git-dir=${gitDir}`, ...args], { encoding: 'utf8' })
// Resolve once. A missing target (e.g. shallow checkout) must fail closed.
const base = git(
  'rev-parse',
  '--verify',
  '--end-of-options',
  `${process.env.MIGRATION_BASE || 'refs/heads/main'}^{commit}`,
).trim()
const history = git('ls-tree', '-r', '-z', '--name-only', '--full-tree', base, '--', ...prefixes)
if (!history) throw new Error(`基准 ${base} 不含迁移，无法校验历史`)
for (const path of history.split('\0').filter(Boolean)) {
  const saved = git('show', `${base}:${path}`)
  const current = readFileSync(join(directory, basename(path)), 'utf8')
  if (saved.replaceAll('\r\n', '\n') !== current.replaceAll('\r\n', '\n'))
    throw new Error(`禁止改写已合入的迁移：${path}`)
}

const files = readdirSync(directory, { withFileTypes: true })
if (!files.length) throw new Error('缺少数据库迁移')
files.sort((a, b) => parseInt(a.name, 10) - parseInt(b.name, 10))
for (const [i, file] of files.entries()) {
  const version = i + 1
  const name = file.name
  if (
    !file.isFile() ||
    !/^\d+_[a-z0-9_]+\.sql$/.test(name) ||
    !name.startsWith(`${String(version).padStart(3, '0')}_`)
  ) {
    throw new Error(`迁移名称非法、重复或缺号：期望 V${version}，实际 ${name}`)
  }
  // Keep SQL literals intact when stripping comments; actual execution is tested by Cargo.
  const sql = readFileSync(join(directory, name), 'utf8')
    .replace(/'(?:''|[^'])*'|"(?:""|[^"])*"|--[^\n]*|\/\*[\s\S]*?\*\//g, s =>
      /^['"]/.test(s) ? "''" : ' ',
    )
    .trim()
    .replace(/\s+/g, ' ')
  const start = version === 1 ? /^PRAGMA foreign_keys = ON; BEGIN;/i : /^BEGIN IMMEDIATE;/i
  const end = new RegExp(`; PRAGMA user_version = ${version}; COMMIT;$`, 'i')
  if (
    !start.test(sql) ||
    !end.test(sql) ||
    (sql.match(/\buser_version\b/gi) || []).length !== 1 ||
    /(?:^|;)\s*(?:BEGIN|COMMIT|END|ROLLBACK|SAVEPOINT|RELEASE)\b/i.test(
      sql.replace(start, '').replace(end, ''),
    )
  ) {
    throw new Error(`${name} 必须使用独立事务，并在 COMMIT 前写入 user_version = ${version}`)
  }
}
console.log(`迁移静态检查通过：V1–V${files.length}，历史基准 ${base.slice(0, 12)}`)
