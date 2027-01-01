import { spawn, spawnSync } from 'node:child_process'
import { readFileSync, readdirSync, watch } from 'node:fs'
import { resolve } from 'node:path'
import { parseArgs } from 'node:util'
import JSON5 from 'json5'
import { parse as parseToml } from 'smol-toml'
import { registerDevIcon } from './dev-icon.mjs'

function split(args) {
  const i = args.indexOf('--')
  return i < 0 ? [args, []] : [args.slice(0, i), args.slice(i + 1)]
}

// Keep the Tauri CLI / Cargo / application argument boundaries. The Linux
// dependency set already includes custom-protocol; it is not a Cargo feature here.
export function launchOptions([command, ...args]) {
  const dev = command === 'dev'
  const [cli, rest] = split(args)
  const [runner, app] = dev ? split(rest) : [rest, []]
  // Tauri accepts space-separated lists as well as repeated or comma-separated flags.
  const options = []
  for (let i = 0; i < cli.length; i++) {
    const arg = cli[i]
    options.push(arg)
    if (['-b', '--bundles', '-f', '--features'].includes(arg)) {
      const items = []
      while (i + 1 < cli.length && !cli[i + 1].startsWith('-')) items.push(cli[++i])
      if (items.length) options.push(items.join(','))
    }
  }
  const flag = { type: 'boolean' }
  const { values } = parseArgs({
    args: options,
    options: {
      target: { type: 'string', short: 't' },
      features: { type: 'string', short: 'f', multiple: true },
      verbose: { ...flag, short: 'v', multiple: true },
      config: { type: 'string', short: 'c', multiple: true },
      runner: { type: 'string', short: 'r' },
      ...(dev
        ? {
            release: flag,
            'no-watch': flag,
            'exit-on-panic': { ...flag, short: 'e' },
            // Static-server options do not control the external Vite devUrl.
            'no-dev-server': flag,
            port: { type: 'string' },
            'no-dev-server-wait': flag,
            'additional-watch-folders': { type: 'string', multiple: true },
          }
        : {
            debug: { ...flag, short: 'd' },
            'no-bundle': flag,
            bundles: { type: 'string', short: 'b', multiple: true },
            ci: flag,
            'no-sign': flag,
            'skip-stapling': flag,
            'no-binary-patching': flag,
            'ignore-version-mismatches': flag,
          }),
    },
  })
  if (values.port !== undefined && (!/^\d+$/.test(values.port) || Number(values.port) > 65535)) {
    throw Error('--port 必须是 0 到 65535 之间的整数')
  }
  const cargo = [dev ? 'run' : 'build', '--bin', 'social-desktop']
  if (dev ? values.release : !values.debug) cargo.push('--release')
  if (values.target) cargo.push('--target', values.target)
  for (const features of values.features ?? []) cargo.push('--features', features)
  if (values.verbose) cargo.push(...values.verbose.map(() => '-v'))
  cargo.push(...runner)
  if (dev) cargo.push('--', ...app, '--runtime=dev')
  const bundle = cli.filter(
    (arg, i) =>
      !['--no-bundle', '--ignore-version-mismatches', '--runner'].includes(arg) &&
      !arg.startsWith('--runner=') &&
      !arg.startsWith('-r') &&
      !['--runner', '-r'].includes(cli[i - 1]),
  )
  return { dev, values, cargo, bundle }
}

function readConfig(input) {
  if (input.trimStart().startsWith('{')) return JSON.parse(input)
  const contents = readFileSync(input, 'utf8')
  return input.endsWith('.toml') ? parseToml(contents) : JSON5.parse(contents)
}

// Preserve explicit nulls in TAURI_CONFIG so the Rust build can remove defaults.
// Objects merge recursively; arrays and scalar values replace the previous value.
function merge(previous, patch) {
  if (!patch || typeof patch !== 'object' || Array.isArray(patch)) return patch
  const result = Object.create(null)
  if (previous && typeof previous === 'object' && !Array.isArray(previous))
    Object.assign(result, previous)
  for (const [key, value] of Object.entries(patch)) result[key] = merge(result[key], value)
  return result
}

function run(command, args, cwd) {
  const result = spawnSync(command, args, { cwd, stdio: 'inherit' })
  if (result.error) throw result.error
  process.exitCode = result.status ?? 1
  return result.status === 0
}

export async function launchLinux(args) {
  const { dev, values, cargo, bundle } = launchOptions(args)
  const base = readConfig('src-tauri/tauri.conf.json')
  const linux = readConfig('src-tauri/tauri.linux.conf.json')
  const overrides = (values.config ?? []).map(readConfig).reduce(merge, {})
  const config = merge(merge(base, linux), overrides)
  if (config.version !== '../package.json') {
    throw Error(
      `Tauri 合并配置 version：实际 ${JSON.stringify(config.version)}，期望不覆盖 package.json 的产品版本`,
    )
  }
  if (values.config) process.env.TAURI_CONFIG = JSON.stringify(overrides)
  const build = config.build ?? {}
  const runner = values.runner ?? build.runner ?? 'cargo'
  const command = typeof runner === 'string' ? runner : runner.cmd
  const cwd = resolve('src-tauri', runner.cwd ?? '.')
  if (build.features?.length) cargo.splice(1, 0, '--features', build.features.join(','))
  if (runner.args) cargo.unshift(...runner.args)
  if (dev) return startDev(command, cwd, cargo, values)

  // The project hook is npm run build (check, Vite and Linux web resources).
  // Like Tauri, run the effective hook once, relative to the frontend by default.
  const hook = build.beforeBuildCommand
  const script = typeof hook === 'string' ? hook : hook?.script
  if (hook != null && typeof script !== 'string') throw Error('beforeBuildCommand 缺少 script')
  if (values.debug) process.env.TAURI_ENV_DEBUG = 'true'
  else delete process.env.TAURI_ENV_DEBUG
  if (script) {
    const hookDir = hook.cwd ? resolve('src-tauri', hook.cwd) : undefined
    if (!run('sh', ['-c', script], hookDir)) return
  }
  if (!run(command, cargo, cwd)) return
  if (values['no-bundle'] || (!config.bundle?.active && !values.bundles)) return
  process.argv.splice(2, Infinity, 'bundle', ...bundle)
  await import('@tauri-apps/cli/tauri.js')
}

async function startDev(command, cwd, cargo, values) {
  try {
    await registerDevIcon()
  } catch (error) {
    console.warn(`[DEV] 无法注册 Linux 开发图标：${error.message}`)
  }
  delete process.env.VITE_DEV_PORT
  const { createServer } = await import('vite')
  const server = await createServer()
  try {
    await server.listen(0)
    const port = server.httpServer.address().port
    process.env.VITE_DEV_PORT = String(port)
    process.env.SOCIAL_DEV_URL = `http://127.0.0.1:${port}`
    console.log(`[DEV] 使用动态前端端口：${process.env.SOCIAL_DEV_URL}`)
    await runDesktop(command, cwd, cargo, values)
  } finally {
    await server.close()
  }
}

async function runDesktop(command, cwd, cargo, values) {
  let child, timer, resume
  let restart = false
  let stopping = false
  const watchers = []
  // Cargo may still be compiling when a change or signal arrives. Stop the
  // entire isolated process group, never the terminal or another checkout.
  function stopChild() {
    if (!child?.pid) return
    try {
      process.kill(-child.pid, 'SIGTERM')
    } catch (error) {
      if (error.code !== 'ESRCH') throw error
    }
  }
  function stop() {
    stopping = true
    resume?.()
    stopChild()
  }
  function changed() {
    clearTimeout(timer)
    timer = setTimeout(() => {
      restart = true
      resume?.()
      stopChild()
    }, 200)
  }
  process.once('exit', stop)
  process.once('SIGINT', stop)
  process.once('SIGTERM', stop)
  process.once('SIGHUP', stop)
  try {
    if (!values['no-watch']) {
      // Exclude target, generated schemas, Vite files and local databases.
      const roots = readdirSync('..', { withFileTypes: true })
        .filter(entry => entry.isDirectory() && entry.name.startsWith('social-'))
        .map(entry => `../${entry.name}`)
      watchers.push(
        watch('..', (_, file) => {
          if (file === 'Cargo.toml' || file === 'Cargo.lock') changed()
        }),
      )
      for (const dir of ['src-tauri', ...roots, ...(values['additional-watch-folders'] ?? [])]) {
        watchers.push(
          watch(dir, { recursive: true }, (_, file) => {
            if (file !== 'gen' && !file?.startsWith('gen/')) changed()
          }),
        )
      }
    }
    do {
      restart = false
      child = spawn(command, cargo, { cwd, stdio: 'inherit', detached: true })
      const status = await new Promise((resolve, reject) => {
        child.once('error', reject)
        child.once('exit', resolve)
      })
      child = undefined
      if (status === 101 && watchers.length && !values['exit-on-panic'] && !restart && !stopping) {
        // Cargo compilation errors and panics both return 101. Keep Vite alive for the fix.
        await new Promise(resolve => {
          resume = resolve
        })
        resume = undefined
      }
      if (!restart) process.exitCode = status ?? 1
    } while (restart && !stopping)
  } finally {
    for (const watcher of watchers) watcher.close()
    clearTimeout(timer)
    process.off('exit', stop)
    process.off('SIGINT', stop)
    process.off('SIGTERM', stop)
    process.off('SIGHUP', stop)
  }
}
