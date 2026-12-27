import { mkdir, readFile, rename, stat, writeFile } from 'node:fs/promises'
import { homedir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const host = '127.0.0.1'

// The parent owns the server lifetime, even when Vite runs with CI=true.
process.stdin.once('end', () => process.exit(0))
process.stdin.resume()

try {
  const csp = await readFile(new URL('./content-security-policy.txt', import.meta.url), 'utf8')
  if (!csp.trim() || !(await stat(new URL('./dist/index.html', import.meta.url))).isFile()) {
    throw new Error('正式版前端资源不完整')
  }

  process.env.NODE_ENV = 'production'
  delete process.env.__VITE_ADDITIONAL_SERVER_ALLOWED_HOSTS
  // Rolldown must load the packaged native binding, not an environment override.
  delete process.env.NAPI_RS_NATIVE_LIBRARY_PATH
  delete process.env.NAPI_RS_FORCE_WASI
  delete process.env.NAPI_RS_WASI_FLAVOR
  const { preview } = await import('vite')
  // WebKit keys saved UI preferences by origin. Prefer the previous dynamic
  // port, but never navigate until this process owns the listener.
  const cache = join(process.env.XDG_CACHE_HOME || join(homedir(), '.cache'), 'social-desktop')
  const portFile = join(cache, 'web-port')
  const previous = Number(await readFile(portFile, 'utf8').catch(() => ''))
  const preferred =
    Number.isInteger(previous) && previous >= 1024 && previous < 65536 ? previous : 0
  const serve = port =>
    preview({
      root: fileURLToPath(new URL('.', import.meta.url)),
      configFile: false,
      envDir: false,
      envPrefix: [],
      publicDir: false,
      logLevel: 'silent',
      build: { outDir: 'dist' },
      preview: {
        host,
        port,
        strictPort: true,
        open: false,
        cors: false,
        allowedHosts: [],
        headers: { 'Content-Security-Policy': csp },
      },
    })
  const server = await serve(preferred).catch(error => {
    if (!preferred) throw error
    return serve(0)
  })
  const address = server.httpServer.address()
  if (!address || typeof address === 'string' || address.address !== host || !address.port) {
    await server.close()
    throw new Error('Vite preview 没有绑定到动态回环端口')
  }
  if (address.port !== preferred) {
    try {
      await mkdir(cache, { recursive: true, mode: 0o700 })
      const temporary = `${portFile}.${process.pid}`
      await writeFile(temporary, String(address.port), { flag: 'wx', mode: 0o600 })
      await rename(temporary, portFile)
    } catch {
      // A read-only cache must not prevent startup.
    }
  }
  process.stdout.write(`ready ${address.port}\n`)
} catch (error) {
  console.error(`正式版前端启动失败：${error.message}`)
  process.exitCode = 1
  process.stdin.pause()
}
