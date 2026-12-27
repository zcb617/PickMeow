import assert from 'node:assert/strict'
import test from 'node:test'
import { checkCalls } from './frontend.mjs'
import { checkBindings } from './contract.mjs'

const generated = 'src/api/generated/commands.ts'
const handwritten = 'src/api/library.ts'
const bypass = 'src/api/bypass.ts'
const core = '@tauri-apps/api/core'
const spectaImport = `import { invoke as __TAURI_INVOKE } from '${core}'`
const generatedSource = `${spectaImport}
import type { InvokeOptions } from '${core}'
import * as __TAURI_EVENT from '@tauri-apps/api/event'
export const commands = {
  metricHistory: (id: string, options?: InvokeOptions) => __TAURI_INVOKE<number>('metric_history', { id }, options),
  syncMetrics: (id: string) => __TAURI_INVOKE<number>('sync_metrics', { id }),
}
export const listen = (name: string) => __TAURI_EVENT.listen(name, () => {})`
const typed = ['metric_history', 'sync_metrics']
const legacy = ['list_articles', 'get_cover']
const invokeImport = `import { Channel, invoke } from '${core}'`
const handwrittenSource = `${invokeImport}
import { commands as specta } from './generated/commands'
export const metricHistory = specta.metricHistory
export const articles = () => invoke('list_articles', { progress: new Channel() })
export const cover = () => invoke(\`get_cover\`)`
const files = { [generated]: generatedSource, [handwritten]: handwrittenSource }

function rejects(overrides, location, message, expectedTyped = typed, expectedLegacy = legacy) {
  assert.throws(
    () => checkCalls({ ...files, ...overrides }, expectedTyped, expectedLegacy),
    error => {
      assert.ok(error instanceof Error)
      assert.ok(error.message.startsWith(`${location}: `), error.message)
      assert.match(error.message, message)
      return true
    },
  )
}

test('all generated commands and consumers pass without a fixed command count', () => {
  const clean = {
    [generated]: generatedSource,
    [handwritten]: handwrittenSource.split('\n').slice(1, 3).join('\n'),
  }
  assert.match(checkBindings(clean, { typed, legacy: [] }), /100.00%），0 个未配置/)
  assert.throws(() => checkBindings({}, { typed: [], legacy: [] }), /范围为空/)
  assert.throws(
    () =>
      checkBindings(
        { ...clean, [bypass]: `${invokeImport}; invoke('sync_metrics')` },
        { typed, legacy: [] },
      ),
    /接口 sync_metrics/,
  )
})

test('matching handwritten calls still block acceptance and report every call site', () => {
  const mixed = {
    ...files,
    'src/api/cover.js': `${invokeImport}; invoke('get_cover'); invoke('get_cover')`,
  }
  const definitions = new Map([['get_cover', 'src-tauri/src/commands/mod.rs:42:1']])
  assert.throws(
    () => checkBindings(mixed, { typed, legacy }, definitions),
    error => {
      assert.match(error.message, /共 4 个接口，2 个已配置自动生成（50.00%），2 个未配置/)
      assert.match(
        error.message,
        /get_cover @ src-tauri\/src\/commands\/mod.rs:42:1：手写 invoke @ src\/api\/cover.js:1:\d+, src\/api\/cover.js:1:\d+, src\/api\/library.ts:5:/,
      )
      assert.match(error.message, /list_articles .*src\/api\/library.ts:4:/)
      return true
    },
  )
})

test('even a single unused legacy registration blocks acceptance, including on an incomplete scan', () => {
  const registry = { typed, legacy: ['unused'] }
  assert.throws(
    () => checkBindings({ [generated]: generatedSource }, registry),
    /unused .*未找到前端调用/,
  )
  assert.throws(
    () => checkBindings({}, registry),
    /找不到自动生成的前端调用文件[\s\S]*unused .*前端扫描未完成/,
  )
})

test('checkCalls requires the generated file and exact command-set coverage', () => {
  assert.throws(
    () => checkCalls({}, [], []),
    /src\/api\/generated\/commands\.ts:1: 找不到自动生成的前端调用文件/,
  )
  rejects(
    { [generated]: generatedSource.replace(/^  syncMetrics:.*\n/m, '') },
    `${generated}:1`,
    /缺少命令 sync_metrics/,
  )
  assert.throws(
    () =>
      checkBindings(
        {
          ...files,
          [handwritten]: handwrittenSource.replace(
            /^export const cover.*/m,
            '// invoke("get_cover")',
          ),
        },
        { typed, legacy },
      ),
    /get_cover .*未找到前端调用/,
  )
})

for (const name of ['list_articles', 'not_registered']) {
  test(`checkCalls rejects unexpected generated command ${name}`, () => {
    rejects(
      { [generated]: generatedSource.replace('sync_metrics', name) },
      `${generated}:6`,
      new RegExp(name),
    )
  })
}

for (const [description, statement, message] of [
  ['handwritten trial command', `invoke('metric_history')`, /接口 metric_history/],
  ['unknown command', `invoke('not_registered')`, /not_registered/],
  ['nonliteral command', `const name = 'list_articles'; invoke(name)`, /静态字符串字面量/],
  ['interpolated command', 'invoke(`list_${suffix}`)', /静态字符串字面量/],
  ['missing command argument', 'invoke()', /静态字符串字面量/],
  ['spread command arguments', `invoke(...['get_cover'])`, /静态字符串字面量/],
  ['passing invoke as a callback', 'wrap(invoke)', /只能直接调用/],
  ['renaming after import', `const run = invoke; run('metric_history')`, /只能直接调用/],
  ['object shorthand reference', 'export const fns = { invoke }', /只能直接调用/],
  ['indirect invocation', `invoke.call(null, 'metric_history')`, /只能直接调用/],
  ['optional invocation', `invoke?.('metric_history')`, /只能直接调用/],
  ['local re-export', 'export { invoke as run }', /只能直接调用/],
  ['shadowing the imported binding', 'function fake(invoke: Function) {}', /遮蔽/],
]) {
  test(`checkCalls rejects ${description}`, () => {
    rejects({ [handwritten]: `${handwrittenSource}\n${statement}` }, `${handwritten}:6`, message)
  })
}

for (const [description, statement, message] of [
  ['aliased invoke import', `import { invoke as run } from '${core}'`, /不得改名导入/],
  ['type-only invoke import', `import type { invoke } from '${core}'`, /必须为值导入/],
  ['namespace core import', `import * as tauri from '${core}'`, /只允许命名导入/],
  ['default core import', `import tauri from '${core}'`, /只允许命名导入/],
  ['side-effect core import', `import '${core}'`, /只允许命名导入/],
  ['core re-export', `export { invoke as run } from '${core}'`, /不得转导出/],
  ['star core re-export', `export * from '${core}'`, /不得转导出/],
  ['root API core import', `import { core as tauri } from '@tauri-apps/api'`, /标准路径/],
  ['deep core import', `import { invoke as run } from '/node_modules/${core}.js'`, /标准路径/],
  ['TS import equals', `import tauri = require('${core}')`, /静态命名导入/],
  ['dynamic core import', `const tauri = import('${core}')`, /静态命名导入/],
  ['CommonJS core import', `const { invoke: run } = require('${core}')`, /静态命名导入/],
  ['unknown dynamic import', `const tauri = import(corePath)`, /无法检查动态模块路径/],
  ['unknown CommonJS import', `const { invoke: run } = require(corePath)`, /无法检查动态模块路径/],
  ['indirect CommonJS loader', `const load = require; load(corePath)`, /无法检查间接 require/],
  ['property CommonJS loader', `module['require'](corePath)`, /无法检查间接 require/],
  ['global core', `window.__TAURI__.core.invoke('metric_history')`, /Tauri 全局对象/],
  [
    'global internals',
    `const { invoke: run } = globalThis['__TAURI_INTERNALS__']`,
    /Tauri 全局对象/,
  ],
]) {
  test(`checkCalls rejects ${description}`, () => {
    rejects({ [bypass]: `\n${statement}` }, `${bypass}:2`, message)
  })
}

test('checkCalls applies the direct, static call requirement to the generated alias', () => {
  rejects(
    { [generated]: generatedSource.replace("'sync_metrics'", 'command') },
    `${generated}:6`,
    /静态字符串字面量/,
  )
  rejects(
    { [generated]: `${generatedSource}\nconst run = __TAURI_INVOKE` },
    `${generated}:9`,
    /只能直接调用/,
  )
})

test('checkCalls cannot count a handwritten trial call even if incorrectly listed as legacy', () => {
  rejects(
    {
      [handwritten]: handwrittenSource.replace("invoke('list_articles'", "invoke('metric_history'"),
    },
    `${handwritten}:4`,
    /接口 metric_history/,
    typed,
    [...legacy, 'metric_history'],
  )
})

test('checkCalls reports malformed JS/TS with a source line', () => {
  const js = 'src/api/broken.js'
  rejects({ [js]: '\nconst broken = )' }, `${js}:2`, /Expression expected/)
})
