import { spawnSync } from 'node:child_process'
import { createServer } from 'node:net'
import { delimiter } from 'node:path'

// Cargo compares the full string, even when a shell just prepends the same SDK again.
const paths = process.env.PKG_CONFIG_PATH
if (paths) {
  process.env.PKG_CONFIG_PATH = [...new Set(paths.split(delimiter))].join(delimiter)
}

function pickFreePort() {
  return new Promise((resolve, reject) => {
    const server = createServer()
    server.unref()
    server.on('error', reject)
    server.listen(0, '127.0.0.1', () => {
      const address = server.address()
      const port = typeof address === 'object' && address ? address.port : 0
      server.close(err => {
        if (err) reject(err)
        else if (!port) reject(new Error('无法分配可用端口'))
        else resolve(port)
      })
    })
  })
}

const [, , tool, ...args] = process.argv
if (tool === 'tauri') {
  process.argv.splice(2, 1)
  delete process.env.SOCIAL_DEV_URL
  const separator = args.indexOf('--')
  const help = args
    .slice(0, separator < 0 ? args.length : separator)
    .some(arg => ['--help', '-h', '--version', '-V'].includes(arg))
  const command = args.findIndex(arg => !/^(-v+|--verbose)$/.test(arg))
  if (process.platform === 'linux' && !help && ['dev', 'build'].includes(args[command])) {
    const { launchLinux } = await import('./linux-launch.mjs')
    await launchLinux([args[command], ...args.slice(0, command), ...args.slice(command + 1)])
  } else {
    if (args[0] === 'dev' && !help) {
      const port = await pickFreePort()
      process.env.VITE_DEV_PORT = String(port)
      const devUrl = `http://127.0.0.1:${port}`
      process.env.SOCIAL_DEV_URL = devUrl
      process.argv.splice(3, 0, '--config', JSON.stringify({ build: { devUrl } }))
      // CLI options, Cargo options, then arguments for the desktop process.
      for (let n = args.filter(arg => arg === '--').length; n < 2; n++) process.argv.push('--')
      process.argv.push('--runtime=dev')
      console.log(`[DEV] 使用动态前端端口：${devUrl}`)
    }
    await import('@tauri-apps/cli/tauri.js')
  }
} else if (tool === 'cargo') {
  const result = spawnSync('cargo', args, { stdio: 'inherit' })
  if (result.error) throw result.error
  process.exitCode = result.status ?? 1
} else {
  throw new Error(`Unknown tool: ${tool}`)
}
