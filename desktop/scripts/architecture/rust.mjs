import { spawnSync } from 'node:child_process'
import { readFileSync } from 'node:fs'

// --extern makes every binary visible to rustc. Enforce the old production edges
// on original imports (including renamed crates), before resolving local aliases.
const binaries = new Set(
  [
    ...readFileSync(new URL('../../../.cargo/config.toml', import.meta.url), 'utf8').matchAll(
      /--extern\s+(\w+)=/g,
    ),
  ].map(match => match[1]),
)
const allowedBinaries = {
  'social-api': ['axum', 'base64', 'futures_util', 'subtle', 'tokio', 'serde', 'serde_json'],
  'social-common': [
    'base64',
    'futures_util',
    'reqwest',
    'serde',
    'serde_json',
    'tokio',
    'tokio_tungstenite',
    'url',
  ],
  'social-dao': ['chrono', 'pinyin', 'rusqlite', 'serde', 'serde_json', 'tempfile', 'toml_edit'],
  'social-dto': ['serde', 'serde_json'],
  'social-model': ['serde', 'serde_json', 'chrono', 'url'],
  'social-service': [
    'base64',
    'chrono',
    'getrandom',
    'infer',
    'percent_encoding',
    'pinyin',
    'serde',
    'serde_json',
    'tokio',
    'url',
    'webbrowser',
  ],
  'src-tauri': [
    'tauri',
    'tauri_plugin_dialog',
    'serde',
    'serde_json',
    'same_file',
    'tempfile',
    'glib',
    'gio',
    'gdk',
    'gtk',
  ],
}

export function checkBuildScripts(files) {
  for (const [file, facts] of Object.entries(parse(files))) {
    for (const fact of facts) {
      if (fact.kind === 'unsupported')
        throw Error(`构建脚本无法检查：${file}:${fact.line} ${fact.target}`)
      if (!['import', 'path'].includes(fact.kind)) continue
      const root = binaryRoot(fact)
      if (!binaries.has(root) || (file === 'src-tauri/build.rs' && root === 'tauri_build')) continue
      throw Error(`构建脚本禁止依赖：${file}:${fact.line} → ${root}`)
    }
  }
}

function binaryRoot(f) {
  if (f.kind === 'path' && !f.target.includes('::')) return false
  return f.target.replaceAll('r#', '').split('::')[0]
}

function forbiddenBinary(f) {
  const root = binaryRoot(f)
  const pkg = f.file.replace(/^\.\.\//, '').split('/')[0]
  return binaries.has(root) && !allowedBinaries[pkg]?.includes(root)
}

// Keep the parser separate from the application crate: no WebKit, Tauri or app build required.
function parse(files) {
  const run = spawnSync(
    'cargo',
    ['run', '--quiet', '--locked', '--manifest-path', '../tools/arch-check/Cargo.toml'],
    {
      input: JSON.stringify(files),
      encoding: 'utf8',
      maxBuffer: 32 * 1024 * 1024,
    },
  )
  if (run.error) throw run.error
  if (run.status !== 0) throw Error(`Rust AST 检查未完成：${run.stderr}`)
  return JSON.parse(run.stdout)
}

const join = (...parts) => parts.filter(Boolean).join('::')
const workspaceCrates = new Set([
  'social_api',
  'social_common',
  'social_dao',
  'social_dto',
  'social_model',
  'social_service',
  'social_desktop',
])
const fileCrate = file => {
  if (file.startsWith('src-tauri/src/')) return 'social_desktop'
  const match = /^\.\.\/(social-\w+)\/src\//.exec(file)
  if (match) return match[1].replaceAll('-', '_')
  throw Error(`无法识别文件所属工程：${file}`)
}
const relativeModule = file =>
  file
    .replace(/^(?:src-tauri|\.\.\/social-\w+)\/src\//, '')
    .replace(/\.rs$/, '')
    .replace(/^(main|lib)$|\/mod$/, '')
    .replaceAll('/', '::')
const location = f => `${f.file}:${f.line}:${f.column}`
const scopeKey = (f, scopes = f.scopes) => `${f.file}/${f.mod}/${scopes.join('/')}`

// Resolve lexical aliases first, then walk module-level re-exports. A use in a block
// must not shadow an alias in a different function. No type inference is attempted.
function resolver(facts, modules) {
  const bindings = new Map(),
    exports = new Map()
  for (const f of facts) {
    if (f.kind === 'unsupported')
      throw Error(`${location(f)} 无法解析 ${f.target}，请显式声明模块和导入`)
    if (f.kind !== 'import' || f.alias === '_') continue
    const key = `${scopeKey(f)}/${f.alias}`
    if (bindings.has(key)) throw Error(`${location(f)} 存在歧义的导入 ${f.alias}`)
    bindings.set(key, f)
    if (!f.scopes.length) exports.set(join(f.mod, f.alias), f)
  }

  function resolve(f, seen = new Set()) {
    if (seen.has(f)) throw Error(`${location(f)} 无法解析循环别名 ${f.target}`)
    seen.add(f)
    const parts = f.target.replaceAll('r#', '').split('::')
    let base = ''
    if (parts[0] === 'crate') {
      parts.shift()
      base = f.crate
    } else if (['self', 'super'].includes(parts[0])) {
      const parent = f.mod.split('::')
      if (parts[0] === 'self') parts.shift()
      while (parts[0] === 'super') {
        if (parent.length <= 1) throw Error(`${location(f)} 无法解析 ${f.target}`)
        parts.shift()
        parent.pop()
      }
      base = parent.join('::')
    } else {
      for (let n = f.scopes.length; n >= 0; n--) {
        const alias = bindings.get(`${scopeKey(f, f.scopes.slice(0, n))}/${parts[0]}`)
        if (alias && alias !== f && !(parts.length > 1 && modules.has(join(f.mod, parts[0])))) {
          base = resolve(alias, seen)
          parts.shift()
          break
        }
      }
      if (!base && modules.has(join(f.mod, parts[0]))) base = f.mod
    }
    for (const [i, part] of parts.entries()) {
      base = join(base, part)
      if (i < parts.length - 1 && modules.has(base)) continue
      const alias = exports.get(base)
      if (alias && alias !== f) base = resolve(alias, seen)
    }
    return base
  }
  return resolve
}

// Classify by workspace crate first; only dual-layer crates subdivide by subpackage.
function moduleRole(crate, relMod) {
  const [top, second] = relMod ? relMod.split('::') : []
  switch (crate) {
    case 'social_model':
      return 'model'
    case 'social_dto':
      return 'commandDto'
    case 'social_common':
      return 'browser'
    case 'social_api':
      return 'api'
    case 'social_dao':
      if (top === 'db') return 'db'
      if (top === 'repositories') {
        return second ? `repository:${second.replace(/_repository$/, '')}` : 'repository'
      }
      return 'repository'
    case 'social_service':
      if (top === 'platforms') {
        // Shared process infrastructure has no platform owner.
        if (second === 'ytd') return 'platform'
        return second ? `platform:${second}` : 'platform'
      }
      if (top === 'tasks') {
        return second ? `task:${second}` : 'task'
      }
      if (top === 'services') {
        return second ? `service:${second.replace(/_service$/, '')}` : 'service'
      }
      return top ? `service:${top.replace(/_service$/, '')}` : 'service'
    case 'social_desktop':
      if (top === 'commands') {
        return second ? `command:${second}` : 'command'
      }
      return 'entry'
    default:
      throw Error(`未配置工程所属层：${crate}`)
  }
}

function targetRole(path) {
  if (/^(rusqlite|sqlx|diesel|sqlite)(::|$)/.test(path)) return 'db'
  if (/^tauri::Url(::|$)/.test(path)) return // Re-export of url::Url, not a window or IPC dependency.
  if (/^tauri(::|_|$)/.test(path)) return 'tauri'
  if (
    /^((std|tokio)::(fs|net|process|io::(Read|Write|stdin|stdout|stderr))|reqwest|tokio_tungstenite|webbrowser)(::|$)/.test(
      path,
    )
  )
    return 'io'
  const [crate, ...rest] = path.split('::')
  if (workspaceCrates.has(crate)) return moduleRole(crate, rest.join('::'))
}

function violation(from, to, config) {
  const [a, owner] = from.split(':'),
    [b, other] = to.split(':')
  if (a === 'command' && b === 'db') return 'ARCH-001'
  if (a === 'command' && b === 'repository') return 'ARCH-002'
  if (a === 'service' && b === 'db') return 'ARCH-003'
  if (a === 'service' && b === 'tauri') return 'ARCH-004'
  if (a === 'repository' && b === 'service') return 'ARCH-005'
  if (a === 'model' && b !== 'model') return 'ARCH-006'
  if (a === 'platform' && ['db', 'repository'].includes(b)) return 'ARCH-009'
  // Shared infrastructure may be used by platforms, but cannot depend back on them.
  if (a === 'platform' && b === 'platform' && other && owner !== other) return 'ARCH-010'
  if (
    b === 'repository' &&
    ['service', 'repository'].includes(a) &&
    owner &&
    other &&
    owner !== other
  )
    return 'ARCH-012'
  if (!config.allowed[a]?.includes(b)) return 'ARCH-012'
}

// Collect one complete path per back edge, including cycles within a single layer.
function cycles(graph, report) {
  const visited = new Set(),
    stack = []
  function walk(node) {
    visited.add(node)
    stack.push(node)
    for (const [to, fact] of graph.get(node) ?? []) {
      const index = stack.indexOf(to)
      if (index >= 0) report(fact, 'ARCH-007', [...stack.slice(index), to].join(' → '))
      else if (!visited.has(to)) walk(to)
    }
    stack.pop()
  }
  for (const node of graph.keys()) if (!visited.has(node)) walk(node)
}

const sql =
  /^\s*(?:SELECT\s+.+?\s+FROM\b|SELECT\s+[?*\d]|INSERT\s+(?:OR\s+\w+\s+)?INTO\b|UPDATE\s+\S+\s+SET\b|DELETE\s+FROM\b|(?:CREATE|DROP|ALTER)\s+(?:TABLE|INDEX|VIEW)\b|PRAGMA\s+\w+)/is
const dbMethod = /^(execute_batch|query_row|query_map|query_and_then|prepare_cached)$/
const commonMethod = f =>
  /^(execute|prepare|query)$/.test(f.target) &&
  /^(db|conn|connection|tx|transaction|stmt|statement|sqlite)$/.test(f.alias)

export function checkRust(files, config) {
  return analyzeRust(files, config).issues
}

// IPC coverage uses the same module resolution, aliases and test exclusions as ARCH.
export function analyzeRust(files, config) {
  const parsed = parse(files),
    modules = new Set(),
    tests = new Set(),
    facts = [],
    issues = []
  function report(f, rule, target) {
    issues.push({
      file: f.file,
      line: f.line,
      column: f.column,
      rule,
      target,
      context: join(f.relMod, f.fn) || '<root>',
      kind: f.kind,
    })
  }
  for (const [file, items] of Object.entries(parsed)) {
    const crate = fileCrate(file)
    const rel = relativeModule(file)
    const mod = join(crate, rel)
    for (const f of items) {
      if (f.kind === 'test-module') tests.add(join(mod, ...f.inline, f.target))
    }
  }
  for (const [file, items] of Object.entries(parsed)) {
    const crate = fileCrate(file)
    const rel = relativeModule(file)
    const mod = join(crate, rel)
    if ([...tests].some(t => mod === t || mod.startsWith(`${t}::`))) continue
    modules.add(crate)
    modules.add(mod)
    for (const item of items) {
      const relMod = join(rel, ...item.inline)
      const f = { ...item, file, crate, relMod, mod: join(crate, relMod) }
      if (f.kind === 'module') {
        modules.add(join(f.mod, f.target))
      } else facts.push(f)
    }
  }
  const resolve = resolver(facts, modules),
    commands = new Set(),
    commandFns = new Set(),
    graph = new Map()
  const commandAttributes = facts.filter(
    f => f.kind === 'attribute' && resolve(f) === 'tauri::command',
  )
  for (const f of commandAttributes) {
    if (moduleRole(f.crate, f.relMod) === 'commandDto')
      report(f, 'ARCH-012', 'DTO 不能注册为 Command')
    if (f.crate === 'social_api') report(f, 'ARCH-012', 'API 不能注册为 Command')
    commands.add(join(f.relMod, f.fn))
    commandFns.add(join(f.mod, f.fn))
  }
  for (const f of facts) {
    const from =
      f.command || commandFns.has(join(f.mod, f.fn)) ? 'command' : moduleRole(f.crate, f.relMod)
    if (f.kind === 'literal') {
      if (f.mod !== config.accountSource && /(^|[\\/])关注名单\.md$/.test(f.target))
        report(f, 'ARCH-011', '关注名单.md')
      if (from === 'api' && sql.test(f.target)) report(f, 'ARCH-012', 'API 不能写 SQL')
      if (from.startsWith('service') && sql.test(f.target))
        report(f, 'ARCH-003', f.target.trim().split(/\s/)[0].toUpperCase())
      continue
    }
    if (f.kind === 'method') {
      if ((dbMethod.test(f.target) || commonMethod(f)) && !['entry', 'db'].includes(from)) {
        const rule = violation(from, 'db', config)
        if (rule) report(f, rule, `.${f.target}()`)
      }
      continue
    }
    if (!['import', 'path'].includes(f.kind)) continue
    if (forbiddenBinary(f)) report(f, 'ARCH-012', `未声明的第三方依赖 ${f.target}`)
    if (f.kind === 'path' && ['self', 'super', 'crate'].includes(f.target)) continue
    const path = resolve(f)
    // Single-segment value paths (e.g. a local variable `db`) are not module uses.
    if (
      f.kind === 'path' &&
      (modules.has(path) || workspaceCrates.has(path)) &&
      !f.target.includes('::')
    )
      continue
    if (from === 'api' && /^(?:(?:std|tokio)::fs|tauri)(::|$)/.test(path)) {
      report(f, 'ARCH-012', path)
      continue
    }
    if (from.split(':')[0] === 'command' && commandFns.has(path) && path !== join(f.mod, f.fn)) {
      report(f, 'ARCH-012', path)
      continue
    }
    const to = targetRole(path)
    if (!to) continue
    const rule = violation(from, to, config)
    if (rule) report(f, rule, path)
    if (from !== to && from.includes(':') && to.includes(':')) {
      if (!graph.has(from)) graph.set(from, new Map())
      graph.get(from).set(to, f)
    }
  }
  cycles(graph, report)
  const handlers = facts.filter(
    f =>
      f.kind === 'ipc-handler' &&
      f.crate === 'social_desktop' &&
      f.relMod === '' &&
      f.fn === 'main',
  )
  const registries = facts.filter(
    f => f.kind === 'ipc-registry' && f.crate === 'social_desktop' && f.relMod === '',
  )
  return { issues, commands, commandAttributes, handlers, registries }
}
