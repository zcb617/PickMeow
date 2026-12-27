import { closeSync, ftruncateSync, openSync, readFileSync, readdirSync, writeSync } from 'node:fs'
import JSON5 from 'json5'
import { parse as parseToml } from 'smol-toml'

const root = new URL('../../', import.meta.url)
const cargoManifest = 'desktop/src-tauri/Cargo.toml'
const cargoLock = 'Cargo.lock'
const npmManifest = 'desktop/package.json'
const npmLock = 'desktop/package-lock.json'
const desktopPackage = 'social-desktop'
const versionFormat = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/

function read(path, parse) {
  try {
    const text = readFileSync(new URL(path, root), 'utf8')
    return { text, data: parse(text) }
  } catch (error) {
    throw new Error(`${path}：${error.message}`)
  }
}

function display(value) {
  return value === undefined ? '缺失' : JSON.stringify(value)
}

function expect(field, actual, expected) {
  if (actual !== expected)
    throw new Error(`${field}：实际 ${display(actual)}，期望 ${display(expected)}`)
}

function versionParts(version) {
  const parts =
    typeof version === 'string' ? versionFormat.exec(version)?.slice(1).map(Number) : null
  if (!parts?.every(Number.isSafeInteger)) {
    throw new Error(
      `${cargoManifest} package.version：实际 ${display(version)}，期望无前导零的三段非负整数版本`,
    )
  }
  return parts
}

function noTauriVersionOverride(location, config) {
  if (!config || typeof config !== 'object' || Array.isArray(config)) {
    throw new Error(`${location}：实际 ${display(config)}，期望 Tauri 配置对象`)
  }
  if (config.version != null) {
    throw new Error(
      `${location} version：实际 ${display(config.version)}，期望不覆盖 ${cargoManifest} 的产品版本`,
    )
  }
}

function checkTauriConfigs() {
  const dir = 'desktop/src-tauri/'
  const base = dir + 'tauri.conf.json'
  noTauriVersionOverride(base, read(base, JSON.parse).data)
  for (const name of readdirSync(new URL(dir, root)).sort()) {
    if (name === 'tauri.conf.json') continue
    if (
      /^(?:tauri(?:\.(?:linux|macos|windows|android|ios))?\.conf\.json5?|Tauri(?:\.(?:linux|macos|windows|android|ios))?\.toml)$/.test(
        name,
      )
    ) {
      const path = dir + name
      const parser = name.endsWith('.toml')
        ? parseToml
        : name.endsWith('.json5')
          ? JSON5.parse
          : JSON.parse
      noTauriVersionOverride(path, read(path, parser).data)
    }
  }
  if (process.env.TAURI_CONFIG) {
    noTauriVersionOverride('TAURI_CONFIG', JSON.parse(process.env.TAURI_CONFIG))
  }
}

function replaceTomlVersion({ text }, header, index, previous, next, path) {
  const sections = text.split(/^(?=[\t ]*\[)/m)
  const i = sections.map((s, i) => (header.test(s) ? i : -1)).filter(i => i >= 0)[index]
  const field = /^([\t ]*version[\t ]*=[\t ]*)(["'])([^"'\r\n]*)\2/gm
  const matches = i === undefined ? [] : [...sections[i].matchAll(field)]
  if (matches.length !== 1 || matches[0][3] !== previous) {
    throw new Error(`${path}：无法就地更新 ${desktopPackage} 的版本字段`)
  }
  sections[i] = sections[i].replace(field, (_, prefix, quote) => `${prefix}${quote}${next}${quote}`)
  return sections.join('')
}

function overwrite(fd, bytes) {
  for (let offset = 0; offset < bytes.length;) {
    const count = writeSync(fd, bytes, offset, bytes.length - offset, offset)
    if (!count) throw new Error('未能写入文件内容')
    offset += count
  }
  ftruncateSync(fd, bytes.length)
}

function writeVersions(outputs) {
  const files = []
  let touched = 0
  let path
  try {
    // Open without truncating so an unwritable file stops the bump before any mutation.
    for (const [name, contents] of outputs) {
      path = name
      const fd = openSync(new URL(name, root), 'r+')
      const file = { name, fd, contents }
      files.push(file)
      file.original = readFileSync(fd)
    }
    for (const file of files) {
      path = file.name
      touched++
      overwrite(file.fd, Buffer.from(file.contents))
    }
  } catch (error) {
    const restoreFailures = []
    for (const file of files.slice(0, touched).reverse()) {
      try {
        overwrite(file.fd, file.original)
      } catch (restoreError) {
        restoreFailures.push(`${file.name}：${restoreError.message}`)
      }
    }
    const recovery = restoreFailures.length ? `；恢复失败：${restoreFailures.join('；')}` : ''
    throw new Error(`${path}：升版写入失败：${error.message}${recovery}`)
  } finally {
    for (const { fd } of files) closeSync(fd)
  }
}

function main(command) {
  const cargo = read(cargoManifest, parseToml)
  expect(`${cargoManifest} package.name`, cargo.data.package?.name, desktopPackage)
  const version = cargo.data.package.version
  const parts = versionParts(version)
  if (command === 'show') return console.log(version)
  const bump = ['major', 'minor', 'patch'].indexOf(command)
  if (bump < 0 && command !== 'check')
    throw new Error('用法：version.mjs show|check|patch|minor|major')

  const lock = read(cargoLock, parseToml)
  const desktopRecords = (lock.data.package ?? [])
    .map((entry, index) => ({ entry, index }))
    .filter(({ entry }) => entry.name === desktopPackage && entry.source === undefined)
  expect(`${cargoLock} 本地 ${desktopPackage} 记录数`, desktopRecords.length, 1)
  const { entry, index } = desktopRecords[0]
  const npm = read(npmManifest, JSON.parse).data
  const npmLocked = read(npmLock, JSON.parse).data
  expect(`${cargoLock} ${desktopPackage}.version`, entry.version, version)
  expect(`${npmManifest} version`, npm.version, version)
  expect(`${npmLock} version`, npmLocked.version, version)
  expect(`${npmLock} packages[""].version`, npmLocked.packages?.['']?.version, version)
  checkTauriConfigs()
  if (command === 'check') return console.log(`产品版本校验通过：${version}`)

  parts[bump]++
  parts.fill(0, bump + 1)
  const next = parts.join('.')
  versionParts(next)
  const outputs = [
    [
      cargoManifest,
      replaceTomlVersion(cargo, /^[\t ]*\[package\]/, 0, version, next, cargoManifest),
    ],
    [
      cargoLock,
      replaceTomlVersion(lock, /^[\t ]*\[\[package\]\]/, index, version, next, cargoLock),
    ],
    [npmManifest, JSON.stringify({ ...npm, version: next }, null, 2) + '\n'],
    [
      npmLock,
      JSON.stringify(
        {
          ...npmLocked,
          version: next,
          packages: { ...npmLocked.packages, '': { ...npmLocked.packages[''], version: next } },
        },
        null,
        2,
      ) + '\n',
    ],
  ]
  writeVersions(outputs)
  console.log(`产品版本：${version} → ${next}`)
}

try {
  main(process.argv[2])
} catch (error) {
  console.error(error.message)
  process.exitCode = 1
}
