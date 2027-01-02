import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { checkYtdUpdate, updateYtd, ytdStatus, type YtdStatus } from './api/ytd'

export function useYtdUpdates(enabled = true) {
  const status = ref<YtdStatus>()
  const error = ref('')
  const pending = ref(false)
  const phase = computed(() => status.value?.phase ?? 'idle')
  const busy = computed(
    () => pending.value || phase.value === 'checking' || phase.value === 'updating',
  )
  let timer: ReturnType<typeof setTimeout> | undefined
  let generation = 0
  let disposed = false

  function scheduleRefresh() {
    clearTimeout(timer)
    if (!disposed) {
      const interval = phase.value === 'checking' || phase.value === 'updating' ? 500 : 2000
      timer = setTimeout(refresh, interval)
    }
  }
  async function refresh() {
    if (!enabled || disposed) return
    clearTimeout(timer)
    const id = ++generation
    try {
      const result = await ytdStatus()
      if (!disposed && id === generation) status.value = result
    } catch (reason) {
      if (!disposed && id === generation) error.value = String(reason)
    } finally {
      if (id === generation) scheduleRefresh()
    }
  }
  watch(phase, scheduleRefresh)
  onMounted(refresh)
  onBeforeUnmount(() => {
    disposed = true
    generation++
    clearTimeout(timer)
  })

  async function execute(kind: 'checking' | 'updating') {
    if (!enabled || disposed || busy.value) return
    generation++
    pending.value = true
    error.value = ''
    if (status.value) status.value.phase = kind
    try {
      const result = await (kind === 'checking' ? checkYtdUpdate() : updateYtd())
      generation++
      if (!disposed) status.value = result
    } catch (reason) {
      if (!disposed) error.value = String(reason)
    } finally {
      await refresh()
      pending.value = false
    }
  }
  const check = () => execute('checking')
  const update = () => execute('updating')
  return { status, error, phase, busy, refresh, check, update }
}

export type YtdUpdatesController = ReturnType<typeof useYtdUpdates>
