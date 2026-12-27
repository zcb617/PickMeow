import { readFileSync, readdirSync } from 'node:fs'
import { sourceRoots } from '../../../scripts/workspace.mjs'
import { checkBuildScripts, checkRust } from './rust.mjs'
import { checkFrontend } from './frontend.mjs'

const readJson = file => JSON.parse(readFileSync(file, 'utf8'))
const ids = Array.from({ length: 12 }, (_, i) => `ARCH-${String(i + 1).padStart(3, '0')}`)
const roles = [
  'api',
  'command',
  'commandDto',
  'task',
  'service',
  'repository',
  'model',
  'platform',
  'browser',
  'db',
  'entry',
]

export function rules() {
  const config = readJson('architecture/rules.json')
  const isRole = role => typeof role === 'string' && roles.includes(role.split(':')[0])
  if (
    Object.keys(config.rules).sort().join() !== ids.join() ||
    ids.some(id => !config.rules[id]?.trim()) ||
    roles.some(
      role =>
        !Array.isArray(config.allowed[role]) ||
        config.allowed[role].some(r => !isRole(r) && !['io', 'tauri'].includes(r)),
    ) ||
    !/^social_dao::repositories::\w+(::\w+)*$/.test(config.accountSource)
  )
    throw Error('架构规则配置无效或缺失')
  return config
}

export function sources(root, pattern) {
  const result = {}
  function walk(dir) {
    for (const item of readdirSync(dir, { withFileTypes: true })) {
      const path = `${dir}/${item.name}`
      if (item.isSymbolicLink()) throw Error(`无法检查符号链接 ${path}`)
      if (item.isDirectory()) walk(path)
      else if (pattern.test(path)) result[path] = readFileSync(path, 'utf8')
    }
  }
  walk(root)
  if (!Object.keys(result).length) throw Error(`${root} 扫描范围为空`)
  return result
}

export function scan(config) {
  const buildScripts = new Set()
  const rust = Object.assign({}, ...sourceRoots(buildScripts).map(root => sources(root, /\.rs$/)))
  checkBuildScripts(
    Object.fromEntries([...buildScripts].map(file => [file, readFileSync(file, 'utf8')])),
  )
  const frontend = sources('src', /\.(?:vue|[cm]?[jt]sx?)$/)
  return [...checkRust(rust, config), ...checkFrontend(frontend)].sort(
    (a, b) =>
      (a.file < b.file ? -1 : a.file > b.file ? 1 : 0) ||
      a.line - b.line ||
      a.column - b.column ||
      (a.rule < b.rule ? -1 : a.rule > b.rule ? 1 : 0),
  )
}

// Fingerprint the AST operation, not the line number. Repeated occurrences count separately.
export const fingerprint = x => [x.rule, x.file, x.context, x.kind, x.target]

export function compare(issues, baseline = readJson('architecture/baseline.json')) {
  const remaining = new Map(),
    added = []
  if (!Array.isArray(baseline)) throw Error('基线格式无效')
  for (const row of baseline) {
    if (
      !Array.isArray(row) ||
      row.length !== 5 ||
      !ids.includes(row[0]) ||
      !row.every(value => typeof value === 'string' && value.length)
    )
      throw Error('基线条目无效')
    const key = JSON.stringify(row)
    remaining.set(key, (remaining.get(key) ?? 0) + 1)
  }
  for (const issue of issues) {
    const key = JSON.stringify(fingerprint(issue))
    if (remaining.get(key)) remaining.set(key, remaining.get(key) - 1)
    else added.push(issue)
  }
  const stale = [...remaining].flatMap(([key, n]) => Array(n).fill(JSON.parse(key)))
  return { added, stale, existing: issues.length - added.length }
}
