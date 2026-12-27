import { checkFrontend } from '../architecture/frontend.mjs'
import { analyzeRust } from '../architecture/rust.mjs'
import { rules } from '../architecture/guard.mjs'
import { checkCalls } from './frontend.mjs'

export const output = 'src/api/generated'

export function checkRegistry(rust, { typed, legacy }) {
  if (!Array.isArray(typed) || !typed.length || !Array.isArray(legacy))
    throw Error('接口清单不完整，或没有任何接口配置了自动生成')
  const names = [...typed, ...legacy]
  if (new Set(names).size !== names.length) throw Error('src-tauri/src/main.rs: IPC 命令重复注册')
  const { commands, commandAttributes, handlers, registries } = analyzeRust(rust, rules())
  const renamed = commandAttributes.find(f => /\brename\s*=/.test(f.alias))
  if (renamed)
    throw Error(
      `${renamed.file}:${renamed.line}: ${renamed.fn} 的命令名必须与函数名一致，不支持 rename`,
    )
  if (!commands.size) throw Error('Rust Command 扫描为空')
  if (handlers.length !== 1 || handlers[0].target !== 'ipc_handler') {
    throw Error(
      'src-tauri/src/main.rs: main 必须通过 .invoke_handler(ipc_handler()) 使用同一份注册清单',
    )
  }
  // Check the production expansion template too, not just the manifest made by the test arm.
  if (
    registries.length !== 1 ||
    registries[0].target !== 'ipc_handler:tauri::generate_handler' ||
    registries[0].alias.replaceAll(/\s/g, '') !== '$(commands::$typed,)+$(commands::$legacy),*'
  ) {
    throw Error(
      'src-tauri/src/main.rs: ipc_handler 必须将 typed 和 legacy 两组完整交给 tauri::generate_handler!',
    )
  }
  for (const name of names) {
    if (!commands.delete(`commands::${name}`))
      throw Error(`src-tauri/src/main.rs: 找不到 Command 定义 commands::${name}`)
  }
  if (commands.size)
    throw Error(`src-tauri/src/main.rs: ipc_registry! 漏注册 ${[...commands].join(', ')}`)
  return new Map(commandAttributes.map(f => [f.fn, `${f.file}:${f.line}:${f.column}`]))
}

export function checkCurrent(file, actual, expected) {
  // Git may check out text as CRLF on Windows. Compare the code, not checkout policy.
  if (actual?.replaceAll('\r\n', '\n') === expected) return
  const lines = actual?.split(/\r?\n/) ?? []
  const wanted = expected.split('\n')
  const changed = wanted.findIndex((line, index) => line !== lines[index])
  const at = changed === -1 ? wanted.length : changed + 1
  const before = lines[at - 1],
    after = wanted[at - 1]
  let column = 0
  while (column < (before?.length ?? 0) && before[column] === after?.[column]) column++
  const excerpt = line => {
    if (line === undefined) return '（缺失）'
    const start = Math.max(0, column - 42),
      end = column + 72
    return `${start ? '…' : ''}${JSON.stringify(line.slice(start, end))}${end < line.length ? '…' : ''}`
  }
  const problem =
    actual === undefined ? '找不到自动生成的文件' : '前端自动生成的文件与后端接口定义不一致'
  throw Error(
    `${file}:${at}:${column + 1}: ${problem}。请确认后端改动后运行 npm run generate:ipc 并核对变化。` +
      `\n  按后端定义应为：${excerpt(after)}\n  当前文件实际为：${excerpt(before)}`,
  )
}

export function scanBindings(files, typed, legacy) {
  const outside = checkFrontend(files).find(issue => issue.rule === 'ARCH-008')
  if (outside) throw Error(`${outside.file}:${outside.line}: ARCH-008 业务命令必须经过 src/api`)
  const api = Object.entries(files).filter(([path]) => path.startsWith('src/api/'))
  for (const [file] of api) {
    if (file.endsWith('.vue')) throw Error(`${file}: src/api 只允许 JS/TS 业务封装`)
  }
  return checkCalls(Object.fromEntries(api), typed, legacy)
}

export function checkBindings(files, { typed, legacy }, definitions = new Map()) {
  const total = typed.length + legacy.length
  if (!total) throw Error('IPC 检查范围为空')
  const summary = `共 ${total} 个接口，${typed.length} 个已配置自动生成（${((100 * typed.length) / total).toFixed(2)}%），${legacy.length} 个未配置。`
  const errors = []
  let calls
  try {
    calls = scanBindings(files, typed, legacy)
  } catch (error) {
    errors.push(error.message)
  }
  // Coverage comes from the checked Rust registry, even when a command is unused
  // or a malformed frontend source prevented a complete scan.
  if (legacy.length) {
    errors.push('以下接口没有自动生成前端调用代码，无法确认参数和返回值是否与后端一致：')
    for (const name of [...legacy].sort()) {
      const sites = calls?.get(name)
      const reason = sites
        ? `手写 invoke @ ${sites.sort().join(', ')}`
        : calls
          ? '未找到前端调用'
          : '前端扫描未完成'
      errors.push(`  ${name} @ ${definitions.get(name) ?? 'src-tauri/src/main.rs'}：${reason}`)
    }
    errors.push(
      '请在 src-tauri/src/main.rs 中将对应接口从 legacy 移到 typed，运行 npm run generate:ipc，改用自动生成的调用方法并补充接口测试。',
    )
  }
  if (errors.length) throw Error([summary, ...errors].join('\n'))
  return summary
}
