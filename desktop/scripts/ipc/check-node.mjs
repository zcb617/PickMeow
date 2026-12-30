import { run } from 'node:test'
import { spec } from 'node:test/reporters'

// A skipped or todo test can emit test:pass and leave the CLI exit code at zero.
const required = new Set([
  'registration must cover real commands, ignore test fixtures and be used at startup',
  'stale or absent bindings are rejected even when the TS signature is unchanged',
  'coverage uses actual Rust command locations and only clears after the final registration is covered',
  'IPC must not escape src/api through aliases, dynamic imports or re-exports',
  'public API sends the correct operation once, including on rejection',
  'response adapter preserves false, null and structured errors without hiding transport failures',
  'public APIs enforce required, nullable and no-data successes',
  'response gate rejects regenerated envelopes with missing, optional or degraded fields',
  'response gate rejects degraded payloads inside generic envelopes and aliases',
  'response gate requires the mode that matches the generated payload nullability',
  'response gate requires the shared adapter and rejects access to raw bindings outside API',
  'task API sends exact payloads, forwards progress and checks raw screenshots',
  'follow and settings wrappers keep flat arguments and rejection',
  'collection and library wrappers keep channels, nullable cancellation and exact keys',
  'library view displays and sorts lossless metrics and relevance ranks',
  'image API accepts only raw ArrayBuffer and propagates rejection',
  'YouTube wrappers preserve nullable channel IDs, task keys and raw covers',
  'favorite wrappers send exact local commands and preserve zero and business rejection',
  'task presentation distinguishes discovery, overall status and skipped operations',
  'all generated commands and consumers pass without a fixed command count',
  'even a single unused legacy registration blocks acceptance, including on an incomplete scan',
])
const tests = run({ files: ['scripts/ipc/suite.mjs'] })
tests.on('test:pass', ({ name, skip, todo }) => {
  if (skip || todo) process.exitCode = 1
  else required.delete(name)
})
tests.on('test:fail', () => {
  process.exitCode = 1
})
tests.on('end', () => {
  for (const name of required) {
    console.error(`必需测试未通过或未执行：${name}`)
    process.exitCode = 1
  }
})
tests.compose(spec).pipe(process.stdout)
