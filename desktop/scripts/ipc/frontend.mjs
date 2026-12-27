import ts from 'typescript'
import { corePath } from '../architecture/frontend.mjs'

const generatedFile = 'src/api/generated/commands.ts'
const core = '@tauri-apps/api/core'
const tauriGlobals = new Set(['__TAURI__', '__TAURI_INTERNALS__'])

export function checkCalls(files, typed, legacy) {
  if (!Object.hasOwn(files, generatedFile))
    throw Error(`${generatedFile}:1: 找不到自动生成的前端调用文件`)
  const typedNames = new Set(typed),
    legacyNames = new Set(legacy)
  const generatedCalls = new Set(),
    handwrittenCalls = new Map()

  for (const [file, source] of Object.entries(files)) {
    const generated = file === generatedFile
    const expected = generated ? typedNames : legacyNames
    const sf = ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true)
    function fail(at, message) {
      const pos = typeof at === 'number' ? at : at.getStart(sf)
      throw Error(`${file}:${sf.getLineAndCharacterOfPosition(pos).line + 1}: ${message}`)
    }
    for (const d of sf.parseDiagnostics)
      fail(d.start, ts.flattenDiagnosticMessageText(d.messageText, '\n'))

    const bindings = new Map()
    for (const statement of sf.statements) {
      if (!ts.isImportDeclaration(statement) || statement.moduleSpecifier.text !== core) continue
      const clause = statement.importClause
      const named = clause?.namedBindings
      if (clause?.name || !named || !ts.isNamedImports(named))
        fail(statement, 'Tauri core 只允许命名导入')
      for (const spec of named.elements) {
        if ((spec.propertyName ?? spec.name).text !== 'invoke') continue
        if (spec.isTypeOnly || clause.isTypeOnly || (!generated && spec.name.text !== 'invoke')) {
          fail(spec, 'invoke 必须为值导入，手写代码不得改名导入')
        }
        if (bindings.has(spec.name.text)) fail(spec, '重复的 invoke 导入')
        bindings.set(spec.name.text, spec)
      }
    }

    function visit(node) {
      const parent = node.parent
      const directCall =
        parent &&
        ts.isCallExpression(parent) &&
        parent.expression === node &&
        !parent.questionDotToken
      if (
        ts.isStringLiteralLike(node) &&
        corePath.test(node.text.replaceAll('\\', '/')) &&
        !(ts.isImportDeclaration(parent) && parent.moduleSpecifier === node && node.text === core)
      ) {
        fail(node, 'Tauri core 只允许从标准路径静态命名导入，不得转导出')
      }
      if ((ts.isIdentifier(node) || ts.isStringLiteralLike(node)) && tauriGlobals.has(node.text)) {
        fail(node, '不得通过 Tauri 全局对象绕过 invoke 导入')
      }
      if (
        (ts.isIdentifier(node) && node.text === 'require' && !directCall) ||
        (ts.isStringLiteralLike(node) &&
          node.text === 'require' &&
          ts.isElementAccessExpression(parent))
      ) {
        fail(node, '无法检查间接 require')
      }
      if (
        ts.isCallExpression(node) &&
        (node.expression.kind === ts.SyntaxKind.ImportKeyword ||
          (ts.isIdentifier(node.expression) && node.expression.text === 'require')) &&
        !(node.arguments[0] && ts.isStringLiteralLike(node.arguments[0]))
      ) {
        fail(node, '无法检查动态模块路径')
      }
      // Reserve each imported invoke name: even a shadowing declaration or a shorthand reference fails.
      if (ts.isIdentifier(node) && bindings.has(node.text) && parent !== bindings.get(node.text)) {
        if (!directCall) {
          fail(node, 'invoke 只能直接调用，不得改名、转交、转导出或遮蔽')
        }
        const command = parent.arguments[0]
        if (!command || !ts.isStringLiteralLike(command))
          fail(node, 'invoke 首参必须是静态字符串字面量')
        if (!generated && typedNames.has(command.text)) {
          fail(command, `接口 ${command.text} 必须使用自动生成的调用方法，不能手写 invoke`)
        }
        if (!expected.has(command.text))
          fail(command, `不允许在此调用命令 ${JSON.stringify(command.text)}`)
        if (generated) generatedCalls.add(command.text)
        else {
          const { line, character } = sf.getLineAndCharacterOfPosition(command.getStart(sf))
          const sites = handwrittenCalls.get(command.text) ?? []
          sites.push(`${file}:${line + 1}:${character + 1}`)
          handwrittenCalls.set(command.text, sites)
        }
      }
      ts.forEachChild(node, visit)
    }
    visit(sf)
  }

  const missingTyped = [...typedNames].filter(name => !generatedCalls.has(name))
  if (missingTyped.length)
    throw Error(`${generatedFile}:1: 自动生成的前端代码缺少命令 ${missingTyped.join(', ')}`)
  return handwrittenCalls
}
