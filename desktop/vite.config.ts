import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'

const node = (
  globalThis as {
    process?: {
      env: Record<string, string | undefined>
      getBuiltinModule(name: 'node:fs'): { readFileSync(path: URL, encoding: 'utf8'): string }
    }
  }
).process!

function readChangelog(): string | null {
  try {
    return node
      .getBuiltinModule('node:fs')
      .readFileSync(new URL('../CHANGELOG.md', import.meta.url), 'utf8')
  } catch (error) {
    // The public source snapshot does not currently include the root changelog.
    if (error instanceof Error && 'code' in error && error.code === 'ENOENT') return null
    throw error
  }
}

function resolveDevPort(): number {
  const raw = node.env.VITE_DEV_PORT
  if (!raw) return 0
  const port = Number(raw)
  if (!Number.isInteger(port) || port <= 0 || port > 65535) {
    throw new Error(`VITE_DEV_PORT 无效：${raw}`)
  }
  return port
}

const devPort = resolveDevPort()

export default defineConfig({
  plugins: [vue()],
  define: { __DESKTOP_CHANGELOG__: JSON.stringify(readChangelog()) },
  envPrefix: ['VITE_', 'TAURI_ENV_DEBUG'],
  clearScreen: false,
  server: {
    host: '127.0.0.1',
    port: devPort,
    strictPort: devPort > 0,
    watch: { ignored: ['**/src-tauri/**', '**/.local/**'] },
    // Setting deny replaces Vite's defaults. Keep them alongside the private data rule.
    fs: {
      deny: [
        '.env',
        '.env.*',
        '*.{crt,pem,key,p12,pfx,cer,der}',
        '.npmrc',
        '.yarnrc.yml',
        '**/.git/**',
        '**/.local/**',
      ],
    },
  },
})
