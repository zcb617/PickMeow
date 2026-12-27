import assert from 'node:assert/strict'
import test from 'node:test'
import { checkResponseBindings } from './response.mjs'

const bindings = `
export const commands = {
  answers: () => invoke<ApiResponse_Serialize<boolean>>('answers'),
  importReport: () => invoke<ApiResponse_Serialize<MaybeReport>>('import_report'),
  watch: () => invoke<ApiResponse_Serialize<NoData>>('watch'),
  getCover: () => invoke<unknown>('get_cover'),
}
type Maybe<T> = T | null
export type MaybeReport = Maybe<{ imported: number }>
export type NoData = null
export type ApiResponse_Serialize<T> = {
  code: number,
  message: string,
  data: T,
  extendData: { [key in string]: unknown } | null,
}`
const raw = ['get_cover']
const wrapper = 'src/api/answers.ts'
const imports = `import { commands as wire } from './generated/commands'
import { unwrapResponse } from './response'
`

test('response gate rejects regenerated envelopes with missing, optional or degraded fields', () => {
  checkResponseBindings({}, bindings, raw)
  for (const [from, to, error] of [
    ['code: number', 'code: string', /\.code/],
    ['message: string', 'message?: string', /\.message/],
    ['data: T', 'data: any', /\.data/],
    ['data: T', 'data: T | null', /\.data/],
    ['extendData:', 'extendData?:', /\.extendData/],
    ['{ [key in string]: unknown }', 'unknown[]', /\.extendData/],
    ['{ [key in string]: unknown } | null', 'any', /\.extendData/],
    ['extendData: { [key in string]: unknown } | null,', '', /四个必需字段/],
    ['ApiResponse_Serialize<boolean>', 'boolean', /answers 必须生成/],
    ['ApiResponse_Serialize<NoData>', 'void', /watch 必须生成/],
    ['invoke<unknown>', 'invoke<ApiResponse_Serialize<null>>', /get_cover 必须生成/],
  ]) {
    assert.throws(() => checkResponseBindings({}, bindings.replace(from, to), raw), error)
  }
  assert.throws(() => checkResponseBindings({}, bindings, ['unregistered']), /get_cover 必须生成/)
})

test('response gate rejects degraded payloads inside generic envelopes and aliases', () => {
  for (const [payload, aliases, invalid] of [
    ['any', '', 'any'],
    ['unknown', '', 'unknown'],
    ['any[]', '', 'any'],
    ['ReadonlyArray<unknown>', '', 'unknown'],
    ['[string, any]', '', 'any'],
    ['Maybe<unknown>', '', 'unknown'],
    [
      'ResultRows',
      'type Value = any; type Rows<T> = { values: T[] }; type ResultRows = Rows<Value>',
      'any',
    ],
    ['ResultMap', 'type Value = unknown; type ResultMap = Record<string, Value>', 'unknown'],
    ['ResultList', 'type ResultList = { rows: ResultList[]; payload: unknown }[]', 'unknown'],
    ['ResultValue', 'type ResultValue = void', 'void'],
    ['boolean | undefined', '', 'undefined'],
    ['never', '', 'never'],
    ['object', '', 'object'],
  ]) {
    const source =
      bindings.replace('ApiResponse_Serialize<boolean>', `ApiResponse_Serialize<${payload}>`) +
      '\n' +
      aliases
    assert.throws(
      () => checkResponseBindings({}, source, raw),
      new RegExp(`answers 的 data.*${invalid}$`),
      payload,
    )
  }
  const valid =
    bindings.replace('ApiResponse_Serialize<boolean>', 'ApiResponse_Serialize<ResultRows>') +
    '\n type Value = boolean | null; type ResultRows = { values: Value[]; group?: string; next: ResultRows | null }'
  checkResponseBindings({ [wrapper]: imports + 'unwrapResponse(wire.answers())' }, valid, raw)
})

test('response gate requires the mode that matches the generated payload nullability', () => {
  checkResponseBindings(
    {
      [wrapper]:
        imports +
        `
    unwrapResponse(wire.answers())
    unwrapResponse(wire.importReport(), 'nullable')
    unwrapResponse(wire.watch(), 'empty')`,
    },
    bindings,
    raw,
  )
  for (const [call, mode, error] of [
    ['answers', ", 'nullable'", /必须省略模式/],
    ['answers', ", 'empty'", /必须省略模式/],
    ['answers', ', undefined', /必须省略模式/],
    ['importReport', '', /必须使用 'nullable' 模式/],
    ['importReport', ", 'empty'", /必须使用 'nullable' 模式/],
    ['watch', '', /必须使用 'empty' 模式/],
    ['watch', ", 'nullable'", /必须使用 'empty' 模式/],
    ['watch', ', mode', /必须使用 'empty' 模式/],
    ['watch', ", 'empty', undefined", /必须使用 'empty' 模式/],
  ]) {
    assert.throws(
      () =>
        checkResponseBindings(
          { [wrapper]: imports + `unwrapResponse(wire.${call}()${mode})` },
          bindings,
          raw,
        ),
      error,
    )
  }
})

test('response gate requires the shared adapter and rejects access to raw bindings outside API', () => {
  checkResponseBindings(
    {
      [wrapper]:
        imports +
        'type Request = Parameters<typeof wire.watch>; export const read = () => unwrapResponse(wire.answers()); wire.getCover()',
      'src/Page.vue': `<script setup lang="ts">import type { ApiResponse_Serialize } from './api/generated/commands'</script>`,
    },
    bindings,
    raw,
  )
  for (const [file, source, error] of [
    [wrapper, imports + 'export const read = () => wire.answers()', /必须直接交给/],
    [
      wrapper,
      imports + 'export const read = async () => (await wire.answers()).data',
      /必须直接交给/,
    ],
    [wrapper, imports + 'export const { answers } = wire', /不得别名赋值/],
    [wrapper, imports + `export const read = wire['answers']`, /不得别名赋值/],
    [wrapper, imports + 'export const read = unwrapResponse(wire.answers)', /只允许直接调用/],
    [wrapper, imports + 'export { wire }', /不得别名赋值/],
    [
      wrapper,
      imports + 'function fake(unwrapResponse) { return unwrapResponse(wire.answers()) }',
      /不得重新绑定/,
    ],
    [
      wrapper,
      imports.replace('./response', './fake') + 'unwrapResponse(wire.answers())',
      /必须直接交给/,
    ],
    [
      wrapper,
      `import * as wire from './generated/commands'; wire.commands.answers()`,
      /只允许.*命名导入/,
    ],
    [wrapper, `export * from './generated/commands'`, /禁止转导出/],
    [wrapper, `const wire = await import('./generated/commands.ts?raw')`, /只允许静态导入/],
    [wrapper, `const wire = import.meta.glob('./generated/*.ts')`, /无法检查 import.meta.glob/],
    [
      'src/Page.vue',
      `<script setup lang="ts">import { commands } from './api/generated/commands'; commands.answers()</script>`,
      /页面必须使用/,
    ],
    ['src/page.ts', `import { commands } from '/src/api/generated/commands.js'`, /页面必须使用/],
    ['src/page.ts', `const { commands } = require('./api/generated/commands')`, /只允许静态导入/],
  ]) {
    assert.throws(() => checkResponseBindings({ [file]: source }, bindings, raw), error)
  }
})
