import {
  copyFile,
  cp,
  lstat,
  mkdir,
  mkdtemp,
  readFile,
  realpath,
  rename,
  rm,
  writeFile,
} from 'node:fs/promises'
import { validateHeaderValue } from 'node:http'
import { basename, dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

// Vite 8's preview imports (including Rolldown's eager imports), not its build-only tools.
const previewPackages = [
  'vite',
  'rolldown',
  '@rolldown/pluginutils',
  'picomatch',
  'tinyglobby',
  'fdir',
]

async function readJson(path) {
  return JSON.parse(await readFile(path, 'utf8'))
}

async function copyTree(source, target) {
  await cp(source, target, {
    recursive: true,
    async filter(path) {
      const entry = await lstat(path)
      if ((!entry.isFile() && !entry.isDirectory()) || basename(path) === 'node_modules') {
        throw new Error(`不是独立的资源文件或目录：${path}`)
      }
      return true
    },
  })
}

function selectBinding(packages, libc) {
  const optional = packages['node_modules/rolldown']?.optionalDependencies ?? {}
  const bindings = Object.keys(optional).filter(name => {
    const locked = packages[`node_modules/${name}`]
    return (
      locked?.os?.includes(process.platform) &&
      locked.cpu?.includes(process.arch) &&
      (locked.libc?.includes(libc) ?? libc === 'glibc')
    )
  })
  if (bindings.length !== 1) {
    throw new Error(
      `锁文件中没有唯一的 Rolldown 原生包：${process.platform}/${process.arch}/${libc}`,
    )
  }
  return bindings[0]
}

async function copyPackage(name, packages, modulesDir, webDir) {
  const source = join(modulesDir, name)
  const locked = packages[`node_modules/${name}`]
  const installedPath = await realpath(source).catch(error => {
    if (error.code !== 'ENOENT') throw error
  })
  if (!locked?.version || installedPath !== source) {
    throw new Error(`未找到锁定的本地包 ${name}，请先运行 npm ci`)
  }
  const manifest = await readJson(join(source, 'package.json'))
  if (manifest.name !== name || manifest.version !== locked.version) {
    throw new Error(`本地包 ${name} 不匹配锁定版本 ${locked.version}，请先运行 npm ci`)
  }
  await copyTree(source, join(webDir, 'node_modules', name))
}

async function copyVideoProject(desktop, target) {
  const source = join(desktop, '../vendor/youtube-video-download-help-skill')
  // Copy only the entry point, its local imports, and the license. In particular,
  // never bundle a workspace .env, cookies, a venv, or previously downloaded files.
  for (const file of [
    'LICENSE',
    'scripts/download_video.py',
    'scripts/utils.py',
    'scripts/x_workspace_download.py',
  ]) {
    const input = join(source, file)
    if (!(await lstat(input)).isFile() || (await realpath(input)) !== input) {
      throw new Error(`不是独立的下载项目文件：${input}`)
    }
    const output = join(target, file)
    await mkdir(dirname(output), { recursive: true })
    await copyFile(input, output)
  }
}

async function prepareReleaseWeb() {
  const desktop = fileURLToPath(new URL('..', import.meta.url))
  const resources = join(desktop, 'resources/linux')
  const dist = join(desktop, 'dist')
  if (!(await lstat(join(dist, 'index.html'))).isFile()) {
    throw new Error('dist/index.html 不是普通文件，请先执行 vite build')
  }
  const { packages } = await readJson(join(desktop, 'package-lock.json'))
  if (!packages?.['node_modules/vite']?.version?.startsWith('8.')) {
    throw new Error('正式版资源准备仅适用于锁定的 Vite 8，请重新验证 preview 运行依赖')
  }
  const libc = process.report.getReport().header.glibcVersionRuntime ? 'glibc' : 'musl'
  const names = [...previewPackages, selectBinding(packages, libc)]
  const modules = await realpath(join(desktop, 'node_modules'))
  const { app } = await readJson(join(desktop, 'src-tauri/tauri.conf.json'))
  const csp = app.security.csp
  if (typeof csp !== 'string' || !csp.trim()) throw new Error('Tauri CSP 必须是非空字符串')
  validateHeaderValue('Content-Security-Policy', csp)

  const staging = await mkdtemp(join(resources, '.web-'))
  try {
    const web = join(staging, 'web')
    await copyTree(dist, join(web, 'dist'))
    for (const name of names) await copyPackage(name, packages, modules, web)
    await copyFile(new URL('./release-web-server.mjs', import.meta.url), join(web, 'server.mjs'))
    await writeFile(join(web, 'content-security-policy.txt'), csp)
    await writeFile(join(web, '.gitkeep'), '')
    const video = join(staging, 'video-download')
    await copyVideoProject(desktop, video)
    await writeFile(join(video, '.gitkeep'), '')
    for (const name of ['web', 'video-download']) {
      const dest = join(resources, name)
      await rm(dest, { recursive: true, force: true })
      await rename(join(staging, name), dest)
    }
  } finally {
    await rm(staging, { recursive: true, force: true })
  }
}

if (process.platform === 'linux') await prepareReleaseWeb()
