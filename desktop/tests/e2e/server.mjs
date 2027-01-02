import { createServer } from 'vite'

// Observe real media reads without replacing bytes returned by the desktop backend.
const server = await createServer({
  logLevel: 'error',
  server: { host: '127.0.0.1', port: 0, strictPort: false, hmr: false, watch: null },
  plugins: [
    {
      name: 'e2e-observe',
      enforce: 'pre',
      transform(source, id) {
        if (!id.endsWith('/src/api/generated/commands.ts')) return
        const binding = 'invoke as __TAURI_INVOKE'
        if (!source.includes(binding)) this.error('IPC 生成绑定已变化，无法监听真实请求')
        return (
          source.replace(binding, 'invoke as realInvoke') +
          `
        function __TAURI_INVOKE(command, args, options) {
          // Opt-in display fixtures; without them every command still reaches real IPC.
          const invoke = () => {
            const fixture = command === 'update_status' ? window.e2eUpdate
              : ['ytd_status', 'check_ytd_update', 'update_ytd'].includes(command) ? window.e2eYtd : null
            if (fixture) {
              return Promise.resolve({ code: 200, message: '', data: structuredClone(fixture), extendData: null })
            }
            return realInvoke(command, args, options)
          }
          if (command === 'get_short_post_media') window.shortMediaCalls?.push(args)
          if (command.endsWith('_article_video') || command === 'get_article_video_poster') {
            window.e2eArticleVideoCalls?.push(command)
          }
          if (command === 'import_archive' && window.e2eImport) return window.e2eImport()
          const pending = window.e2eObservation
          if (pending?.command !== command) return invoke()
          pending.count++
          pending.args = JSON.parse(JSON.stringify(args ?? {}))
          const progress = args?.progress
          if (typeof progress?.onmessage === 'function') {
            const notify = progress.onmessage
            pending.events = []
            progress.onmessage = event => {
              pending.events.push(event)
              notify.call(progress, event)
            }
          }
          const failure = window.e2eAboutErrors?.[command]
          if (failure) delete window.e2eAboutErrors[command]
          const promise = failure
            ? Promise.reject({ code: 500, message: failure, data: null, extendData: null })
            : invoke()
          promise.then(
            value => { pending.response = { resolved: true, value } },
            value => { pending.response = { resolved: false, value } },
          )
          return promise
        }
      `
        )
      },
    },
  ],
})
await server.listen()
const address = server.httpServer?.address()
const port = typeof address === 'object' && address ? address.port : 0
if (!port) throw new Error('E2E Vite 未能分配可用端口')
console.log(`ready ${port}`)
