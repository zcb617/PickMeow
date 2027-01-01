import { spawnSync } from 'node:child_process'

const npm = process.env.npm_execpath
if (!npm) throw Error('请在 desktop/ 下执行 npm run check')

const staged = process.argv.includes('--staged')
const migrations = process.env.DESKTOP_STAGED_MIGRATIONS
if (staged && !['0', '1'].includes(migrations)) {
  throw Error('--staged 仅供 Git 钩子在暂存快照中使用；请直接运行 npm run check')
}

const checks = [
  ['产品版本', 'version:check'],
  ['代码架构', 'check:arch'],
  ['数据库升级', 'check:migrations'],
  ['前后端接口', 'check:ipc'],
  ['前端类型', 'check:frontend'],
  ['前端代码格式', 'check:js-fmt'],
  ['Rust 代码格式', 'check:fmt'],
  ['Rust 编译', 'check:rust'],
  ['Rust 代码质量', 'check:clippy'],
  ['Rust 测试', 'test'],
]

const results = []
for (const [name, script] of checks) {
  if (staged && script === 'test') {
    results.push(`${name}：跳过（提交时不运行全工程测试）`)
    continue
  }
  if (staged && script === 'check:migrations' && migrations === '0') {
    results.push(`${name}：跳过（未涉及迁移相关文件）`)
    continue
  }
  console.log(`\n检查：${name}`)
  const { status, signal, error } = spawnSync(process.execPath, [npm, 'run', script], {
    stdio: 'inherit',
  })
  if (error || signal) console.error(`${name}未完成：${error?.message ?? signal}`)
  const passed = !error && status === 0
  results.push(`${name}：${passed ? '通过' : '未通过'}`)
  if (!passed) process.exitCode = 1
}
console.log('\n检查结果\n' + results.join('\n'))
