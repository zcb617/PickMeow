import { compare, rules, scan } from './architecture/guard.mjs'
import { selfTest } from './architecture/self-test.mjs'

try {
  const config = rules()
  selfTest(config)
  console.log('架构守卫自测通过：ARCH-001 至 ARCH-012')
  const issues = scan(config)
  const { existing, added, stale } = compare(issues)
  for (const x of added) {
    console.error(
      `${x.rule} desktop/${x.file}:${x.line}:${x.column} ${x.context} → ${x.target}\n  ${config.rules[x.rule]}`,
    )
  }
  for (const row of stale) console.error('已修复，请从基线移除：', JSON.stringify(row))
  console.log(`存量 ${existing}  新增 ${added.length}  已修复 ${stale.length}`)
  if (added.length || stale.length) process.exitCode = 1
} catch (e) {
  console.error('架构检查未完成：', e)
  process.exitCode = 2
}
