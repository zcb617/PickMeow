import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import {
  configureUpdates,
  runUpdate,
  updateStatus,
  type UpdateSettings,
  type UpdateAction,
} from './api/updates'

export function useUpdates(enabled = true) {
  const update = ref<Awaited<ReturnType<typeof updateStatus>>>()
  const pending = ref(false)
  const error = ref('')
  const phase = computed(() => update.value?.phase ?? 'unchecked')
  const button = computed(() => {
    switch (phase.value) {
      case 'checking':
        return '正在检查…'
      case 'failed':
        return '重新检查'
      case 'available':
        return '下载更新'
      case 'downloading':
        return '取消下载'
      case 'ready':
        return '重启并安装'
      case 'installing':
        return '正在安装…'
      default:
        return '检查更新'
    }
  })
  const latest = computed(() => {
    switch (phase.value) {
      case 'unchecked':
        return '尚未检查'
      case 'checking':
        return '检查中…'
      case 'failed':
        return '获取失败'
      default:
        return update.value?.latest
    }
  })
  const badge = computed(() => {
    switch (phase.value) {
      case 'current':
        return '已是最新'
      case 'available':
        return '可更新'
      case 'downloading':
        return '下载中'
      case 'ready':
        return '待安装'
      case 'installing':
        return '安装中'
      default:
        return ''
    }
  })
  let timer: ReturnType<typeof setTimeout>
  let generation = 0
  let disposed = false
  async function refresh() {
    if (!enabled || disposed) return
    clearTimeout(timer)
    const id = ++generation
    try {
      const result = await updateStatus()
      if (id === generation) update.value = result
    } catch (reason) {
      error.value = String(reason)
    } finally {
      if (!disposed && id === generation) {
        timer = setTimeout(refresh, phase.value === 'downloading' ? 250 : 2000)
      }
    }
  }
  onMounted(refresh)
  onBeforeUnmount(() => {
    disposed = true
    clearTimeout(timer)
  })

  async function execute(task: () => Promise<unknown>) {
    if (pending.value) return
    pending.value = true
    error.value = ''
    try {
      await task()
    } catch (reason) {
      error.value = String(reason)
    } finally {
      await refresh()
      pending.value = false
    }
  }
  type BooleanSetting = 'autoCheck' | 'autoDownload' | 'ytdAutoCheck' | 'ytdAutoDownload'
  async function setInterval(key: 'checkIntervalHours' | 'ytdCheckIntervalHours', value: number) {
    const settings = update.value?.settings
    if (settings) await execute(() => configureUpdates({ ...settings, [key]: value }))
  }
  function check() {
    if (update.value) update.value.phase = 'checking'
    void execute(() => runUpdate('check'))
  }
  async function toggle(key: BooleanSetting) {
    const settings = update.value?.settings
    if (settings) await execute(() => configureUpdates({ ...settings, [key]: !settings[key] }))
  }
  function act() {
    const actions: Partial<Record<typeof phase.value, UpdateAction>> = {
      available: 'download',
      downloading: 'cancel',
      ready: 'install',
    }
    const action = actions[phase.value] ?? 'check'
    if (update.value && action === 'check') update.value.phase = 'checking'
    void execute(() => runUpdate(action))
  }
  return {
    update,
    pending,
    updateError: error,
    phase,
    button,
    latest,
    badge,
    toggle,
    setInterval,
    check,
    act,
    refresh,
  }
}

export type UpdatesController = ReturnType<typeof useUpdates>
