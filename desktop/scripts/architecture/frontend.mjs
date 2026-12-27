import ts from 'typescript'
import { parse } from 'vue/compiler-sfc'
import { dirname, resolve } from 'node:path'

export const corePath = /(?:^|\/)@tauri-apps\/api(?:$|[?#]|\/(?:core|index)(?:$|[./?#]))/

// Preserve SFC offsets so diagnostics refer to the original .vue file, not generated JS.
export function script(file, source) {
  if (!file.endsWith('.vue')) return { name: file, text: source }
  const { descriptor, errors } = parse(source, { filename: file })
  if (errors.length) throw Error(`${file}: ${errors.join('; ')}`)
  const blocks = [descriptor.script, descriptor.scriptSetup].filter(Boolean)
  let text = '',
    end = 0
  for (const block of blocks.sort((a, b) => a.loc.start.offset - b.loc.start.offset)) {
    if (block.src || ![undefined, 'ts', 'js', 'tsx', 'jsx'].includes(block.lang)) {
      throw Error(`${file}: 无法检查外部脚本或不支持的脚本语言`)
    }
    text += source.slice(end, block.loc.start.offset).replace(/[^\r\n]/g, ' ') + block.content
    end = block.loc.end.offset
  }
  const jsx = blocks.some(b => ['tsx', 'jsx'].includes(b.lang))
  return { name: `${file}.${jsx ? 'tsx' : 'ts'}`, text }
}

export function checkFrontend(files) {
  const options = {
    target: ts.ScriptTarget.ESNext,
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    allowJs: true,
    noLib: true,
    types: [],
  }
  const host = ts.createCompilerHost(options)
  const sources = new Map()
  for (const [file, source] of Object.entries(files)) {
    const { name, text } = script(file, source)
    if (sources.has(resolve(name))) throw Error(`重复脚本路径 ${file}`)
    sources.set(resolve(name), { file, text })
  }
  const { readFile, fileExists, directoryExists } = host
  const directories = new Set([...sources.keys()].map(dirname))
  host.directoryExists = dir => directories.has(resolve(dir)) || directoryExists(dir)
  host.readFile = name => sources.get(resolve(name))?.text ?? readFile(name)
  host.fileExists = name => sources.has(resolve(name)) || fileExists(name)
  const program = ts.createProgram([...sources.keys()], options, host)
  const checker = program.getTypeChecker()
  const issues = []
  const core = '@tauri-apps/api/core'
  function isInvoke(symbol) {
    if (symbol?.flags & ts.SymbolFlags.Alias) symbol = checker.getAliasedSymbol(symbol)
    return (
      symbol?.name === 'invoke' &&
      symbol.declarations?.some(d =>
        d.getSourceFile().fileName.replaceAll('\\', '/').endsWith(`/${core}.d.ts`),
      )
    )
  }
  for (const [name, { file }] of sources) {
    const sf = program.getSourceFile(name)
    if (!sf) throw Error(`未加载 ${file}`)
    for (const d of program.getSyntacticDiagnostics(sf)) {
      throw Error(
        `${file}:${sf.getLineAndCharacterOfPosition(d.start).line + 1}: ${ts.flattenDiagnosticMessageText(d.messageText, '\n')}`,
      )
    }
    const api = file.startsWith('src/api/')
    function report(node, rule = 'ARCH-008', target = `${core}::invoke`) {
      const { line, character } = sf.getLineAndCharacterOfPosition(node.getStart(sf))
      issues.push({
        file,
        line: line + 1,
        column: character + 1,
        rule,
        context: '<script>',
        kind: ts.SyntaxKind[node.kind],
        target,
      })
    }
    function visit(node) {
      if (ts.isStringLiteralLike(node) && /(^|[\\/])关注名单\.md(?:\?|$)/.test(node.text)) {
        report(node, 'ARCH-011', '关注名单.md')
      }
      if (api) return ts.forEachChild(node, visit)
      // A namespace can escape via computed keys or re-exports. Outside the API,
      // only named imports of non-IPC helpers (such as isTauri) are supported.
      if (
        (ts.isImportDeclaration(node) || ts.isExportDeclaration(node)) &&
        node.moduleSpecifier &&
        corePath.test(node.moduleSpecifier.text)
      ) {
        const clause = node.importClause
        if (
          node.moduleSpecifier.text !== core ||
          clause?.name ||
          !clause?.namedBindings ||
          !ts.isNamedImports(clause.namedBindings)
        )
          report(node)
        else if (!checker.getSymbolAtLocation(node.moduleSpecifier))
          throw Error(`${file}: 无法解析 ${core}`)
      }
      if (
        (ts.isIdentifier(node) || ts.isStringLiteralLike(node)) &&
        ['__TAURI__', '__TAURI_INTERNALS__'].includes(node.text)
      )
        report(node)
      if (ts.isImportSpecifier(node) || ts.isExportSpecifier(node)) {
        if (isInvoke(checker.getSymbolAtLocation(node.name))) report(node)
      } else if (ts.isPropertyAccessExpression(node) || ts.isElementAccessExpression(node)) {
        const key = node.name?.text ?? node.argumentExpression?.text
        if (
          key === 'invoke' &&
          (isInvoke(checker.getTypeAtLocation(node.expression).getProperty(key)) ||
            /(?:^|\.)__TAURI__(?:\.core)?$|(?:^|\.)__TAURI_INTERNALS__$/.test(
              node.expression.getText(sf),
            ))
        )
          report(node)
      } else if (ts.isBindingElement(node) && (node.propertyName ?? node.name).text === 'invoke') {
        if (isInvoke(checker.getTypeAtLocation(node.parent).getProperty('invoke'))) report(node)
      } else if (
        ts.isCallExpression(node) &&
        (node.expression.kind === ts.SyntaxKind.ImportKeyword || node.expression.text === 'require')
      ) {
        const specifier = node.arguments[0]
        if (!specifier || !ts.isStringLiteralLike(specifier) || corePath.test(specifier.text))
          report(node)
      } else if (ts.isExternalModuleReference(node) && corePath.test(node.expression.text))
        report(node)
      ts.forEachChild(node, visit)
    }
    visit(sf)
  }
  return issues
}
