import { posix, resolve } from 'node:path'
import ts from 'typescript'
import { script } from '../architecture/frontend.mjs'

const generatedFile = 'src/api/generated/commands.ts'
const unwrapFile = 'src/api/response.ts'
const envelopeName = 'ApiResponse_Serialize'

function parse(file, source) {
  const { name, text } = script(file, source)
  const sf = ts.createSourceFile(name, text, ts.ScriptTarget.Latest, true)
  function fail(node, message) {
    const pos = typeof node === 'number' ? node : node.getStart(sf)
    const { line } = sf.getLineAndCharacterOfPosition(pos)
    throw Error(`${file}:${line + 1}: ${message}`)
  }
  for (const d of sf.parseDiagnostics)
    fail(d.start, ts.flattenDiagnosticMessageText(d.messageText, '\n'))
  return { sf, fail }
}

function envelopeType(sf, fail) {
  const alias = sf.statements.find(
    node => ts.isTypeAliasDeclaration(node) && node.name.text === envelopeName,
  )
  const fields = alias?.type && ts.isTypeLiteralNode(alias.type) ? alias.type.members : []
  if (fields.length !== 4 || alias.typeParameters?.length !== 1) {
    fail(alias ?? 0, `${envelopeName} 必须有一个数据类型参数和四个必需字段`)
  }
  const typeParam = alias.typeParameters[0].name.text
  const expected = new Map([
    ['code', 'number'],
    ['message', 'string'],
    ['data', typeParam],
    ['extendData', '{[keyinstring]:unknown}|null'],
  ])
  for (const field of fields) {
    const name = field.name?.text
    if (
      !ts.isPropertySignature(field) ||
      field.questionToken ||
      !field.type ||
      !expected.has(name) ||
      field.type.getText(sf).replace(/\s/g, '') !== expected.get(name)
    ) {
      fail(field, `${envelopeName}.${name ?? '?'} 必须符合必需字段和数据类型约定`)
    }
    expected.delete(name)
  }
}

function generatedTypeChecker(sf) {
  const options = {
    target: ts.ScriptTarget.ES2022,
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    strict: true,
    types: [],
  }
  const host = ts.createCompilerHost(options)
  const sourcePath = resolve(sf.fileName)
  const getSourceFile = host.getSourceFile
  // Check the fresh export in memory, not the possibly stale checked-in binding.
  host.getSourceFile = (file, ...args) =>
    resolve(file) === sourcePath ? sf : getSourceFile(file, ...args)
  return ts.createProgram([sf.fileName], options, host).getTypeChecker()
}

function degradedType(type, node, checker, seen) {
  if (type.flags & (ts.TypeFlags.Any | ts.TypeFlags.Unknown | ts.TypeFlags.NonPrimitive))
    return type
  if (seen.has(type)) return
  seen.add(type)
  if (type.isUnionOrIntersection()) {
    for (const part of type.types) {
      const degraded = degradedType(part, node, checker, seen)
      if (degraded) return degraded
    }
  } else if (type.flags & ts.TypeFlags.Object) {
    // Do not follow Array methods; only its element types (or tuple slots) cross IPC.
    const children =
      checker.isArrayType(type) || checker.isTupleType(type)
        ? checker.getTypeArguments(type)
        : [
            ...type.getProperties().map(field => checker.getTypeOfSymbolAtLocation(field, node)),
            ...checker.getIndexInfosOfType(type).map(index => index.type),
          ]
    for (const child of children) {
      const degraded = degradedType(child, node, checker, seen)
      if (degraded) return degraded
    }
  }
}

function responseDataMode(node, checker, fail, command) {
  const type = checker.getTypeFromTypeNode(node)
  const parts = type.isUnion() ? type.types : [type]
  const invalid =
    parts.find(
      part => part.flags & (ts.TypeFlags.Undefined | ts.TypeFlags.Void | ts.TypeFlags.Never),
    ) ?? degradedType(type, node, checker, new Set())
  if (invalid)
    fail(
      node,
      `${command} 的 data 必须保留具体 JSON 业务类型，不能退化为 ${checker.typeToString(invalid)}`,
    )
  if (type.flags & ts.TypeFlags.Null) return 'empty'
  return parts.some(part => part.flags & ts.TypeFlags.Null) ? 'nullable' : 'required'
}

function generatedAccessors(bindings, raw) {
  const { sf, fail } = parse(generatedFile, bindings)
  if (!Array.isArray(raw) || new Set(raw).size !== raw.length) fail(0, '原始字节接口清单无效')
  envelopeType(sf, fail)
  const checker = generatedTypeChecker(sf)
  const rawCommands = new Set(raw),
    accessors = new Map()
  const commands = sf.statements
    .filter(ts.isVariableStatement)
    .flatMap(node => [...node.declarationList.declarations])
    .find(node => node.name.getText(sf) === 'commands')
  const object = commands?.initializer
  if (!object || !ts.isObjectLiteralExpression(object)) fail(0, '缺少生成的 commands 对象')
  for (const prop of object.properties) {
    const call =
      ts.isPropertyAssignment(prop) && ts.isArrowFunction(prop.initializer) && prop.initializer.body
    if (
      !call ||
      !ts.isCallExpression(call) ||
      !call.arguments[0] ||
      !ts.isStringLiteralLike(call.arguments[0])
    ) {
      fail(prop, '无法检查生成的调用方法')
    }
    const command = call.arguments[0].text,
      binary = rawCommands.delete(command)
    const type = call.typeArguments?.[0]
    if (
      call.typeArguments?.length !== 1 ||
      (binary
        ? type.kind !== ts.SyntaxKind.UnknownKeyword
        : !ts.isTypeReferenceNode(type) ||
          type.typeName.getText(sf) !== envelopeName ||
          type.typeArguments?.length !== 1)
    ) {
      fail(prop, `${command} 必须生成 ${binary ? '原始字节调用 (unknown)' : `${envelopeName}<T>`}`)
    }
    accessors.set(
      prop.name.getText(sf),
      binary ? 'raw' : responseDataMode(type.typeArguments[0], checker, fail, command),
    )
  }
  if (rawCommands.size) fail(0, `找不到原始字节接口：${[...rawCommands].join(', ')}`)
  return accessors
}

function matchesPath(file, specifier, target) {
  const clean = specifier
    .replaceAll('\\', '/')
    .replace(/[?#].*$/, '')
    .replace(/\.[cm]?[jt]sx?$/, '')
  const path = posix.resolve('/', posix.dirname(file), clean)
  const bare = target.slice(0, -3)
  return path === `/${bare}` || (clean.startsWith('/') && path.endsWith(`/${bare}`))
}

function checkConsumers(files, accessors) {
  for (const [file, source] of Object.entries(files)) {
    if (file === generatedFile) continue
    const { sf, fail } = parse(file, source)
    const importedCommands = new Map(),
      importedUnwrap = new Map()
    const api = file.startsWith('src/api/')
    for (const statement of sf.statements) {
      if (!ts.isImportDeclaration(statement) || !ts.isStringLiteralLike(statement.moduleSpecifier))
        continue
      const specifier = statement.moduleSpecifier.text
      const generated = matchesPath(file, specifier, generatedFile)
      const unwrap = matchesPath(file, specifier, unwrapFile)
      if (!generated && !unwrap) continue
      const clause = statement.importClause,
        named = clause?.namedBindings
      if (clause?.isTypeOnly) continue
      if (generated && (!api || clause?.name || !named || !ts.isNamedImports(named))) {
        fail(statement, '生成绑定的值只允许在 src/api 内命名导入；页面必须使用解包后的 API')
      }
      if (!named || !ts.isNamedImports(named)) continue
      for (const spec of named.elements) {
        if (spec.isTypeOnly) continue
        const imported = (spec.propertyName ?? spec.name).text
        if (generated && imported === 'commands') importedCommands.set(spec.name.text, spec)
        if (unwrap && imported === 'unwrapResponse') importedUnwrap.set(spec.name.text, spec)
      }
    }

    function visit(node) {
      const parent = node.parent
      if (ts.isStringLiteralLike(node) && matchesPath(file, node.text, generatedFile)) {
        if (ts.isExportDeclaration(parent) && parent.moduleSpecifier === node) {
          const typesOnly =
            parent.isTypeOnly ||
            (parent.exportClause &&
              ts.isNamedExports(parent.exportClause) &&
              parent.exportClause.elements.every(spec => spec.isTypeOnly))
          if (!typesOnly) fail(node, '禁止转导出生成绑定的值')
        } else if (!ts.isImportDeclaration(parent) && !ts.isLiteralTypeNode(parent)) {
          fail(node, '生成绑定只允许静态导入')
        }
      }
      if (
        ts.isMetaProperty(node) &&
        ts.isPropertyAccessExpression(parent) &&
        parent.name.text === 'glob'
      ) {
        fail(node, '无法检查 import.meta.glob 是否加载生成绑定')
      }
      if (
        ts.isIdentifier(node) &&
        importedCommands.has(node.text) &&
        parent !== importedCommands.get(node.text)
      ) {
        if (ts.isQualifiedName(parent) && parent.left === node && ts.isTypeQueryNode(parent.parent))
          return
        if (
          !ts.isPropertyAccessExpression(parent) ||
          parent.expression !== node ||
          parent.questionDotToken ||
          !accessors.has(parent.name.text)
        )
          fail(node, '生成 commands 不得别名赋值、展开、转导出或动态访问')
        const call = parent.parent
        if (!ts.isCallExpression(call) || call.expression !== parent || call.questionDotToken) {
          fail(node, '生成接口只允许直接调用')
        }
        const mode = accessors.get(parent.name.text)
        if (mode !== 'raw') {
          const unwrap = call.parent
          if (
            !ts.isCallExpression(unwrap) ||
            !ts.isIdentifier(unwrap.expression) ||
            !importedUnwrap.has(unwrap.expression.text) ||
            unwrap.questionDotToken ||
            unwrap.arguments[0] !== call
          ) {
            fail(node, 'JSON 命令必须直接交给 src/api/response.ts 的 unwrapResponse 解包')
          }
          const arg = unwrap.arguments[1]
          if (
            mode === 'required'
              ? unwrap.arguments.length !== 1
              : unwrap.arguments.length !== 2 || !ts.isStringLiteralLike(arg) || arg.text !== mode
          ) {
            fail(
              node,
              `${parent.name.text} 的 unwrapResponse 必须${mode === 'required' ? '省略模式（data 不可空）' : `使用 '${mode}' 模式`}`,
            )
          }
        }
      }
      if (
        ts.isIdentifier(node) &&
        importedUnwrap.has(node.text) &&
        parent !== importedUnwrap.get(node.text) &&
        (!ts.isCallExpression(parent) || parent.expression !== node || parent.questionDotToken)
      ) {
        fail(node, 'unwrapResponse 不得重新绑定、遮蔽或间接调用')
      }
      ts.forEachChild(node, visit)
    }
    visit(sf)
  }
}

export function checkResponseBindings(files, bindings, raw) {
  const accessors = generatedAccessors(bindings, raw)
  checkConsumers(files, accessors)
}
