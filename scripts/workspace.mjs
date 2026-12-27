import { execFileSync } from 'node:child_process'
import { relative } from 'node:path'

// Production dependencies only. Test fixtures may exercise a higher layer.
const allowed = {
  'social-model': [],
  'social-common': ['social-model'],
  'social-dto': ['social-model'],
  'social-dao': ['social-model'],
  'social-service': ['social-model', 'social-common', 'social-dao'],
  'social-api': ['social-model', 'social-dto', 'social-service'],
  'social-desktop': ['social-model', 'social-dto', 'social-service', 'social-dao', 'social-api'],
  'arch-check': [],
}

export function sourceRoots(buildScripts) {
  const metadata = JSON.parse(
    execFileSync(
      'cargo',
      [
        'metadata',
        '--locked',
        '--format-version',
        '1',
        '--no-deps',
        '--manifest-path',
        '../Cargo.toml',
      ],
      { encoding: 'utf8' },
    ),
  )
  const roots = []
  const missing = new Set(Object.keys(allowed))
  for (const pkg of metadata.packages) {
    if (!missing.delete(pkg.name)) throw Error(`未配置模块边界：${pkg.name}`)
    for (const dep of pkg.dependencies) {
      if (!dep.path) throw Error(`第三方源码依赖只能在 third-party 声明：${pkg.name} → ${dep.name}`)
      if (dep.kind === 'dev') continue
      if (
        pkg.name === 'social-api' &&
        /^(tauri($|-)|rusqlite$|sqlite$|sqlx$|diesel$)/.test(dep.name)
      ) {
        throw Error(`禁止接入层依赖：${dep.name}`)
      }
      if (dep.rename || !allowed[pkg.name].includes(dep.name)) {
        throw Error(`禁止跨模块依赖：${pkg.name} → ${dep.name}`)
      }
    }
    for (const target of pkg.targets) {
      if (target.kind.includes('custom-build')) {
        buildScripts.add(relative(process.cwd(), target.src_path).replaceAll('\\', '/'))
      }
    }
    if (pkg.name !== 'arch-check') {
      roots.push(
        relative(process.cwd(), pkg.manifest_path.replace(/Cargo.toml$/, 'src')).replaceAll(
          '\\',
          '/',
        ),
      )
    }
  }
  if (missing.size) throw Error(`缺少 Workspace 成员：${[...missing].join(', ')}`)
  return roots
}
