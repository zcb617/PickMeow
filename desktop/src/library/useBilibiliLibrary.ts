import { computed, onScopeDispose, reactive, ref, watch, type Ref } from 'vue'
import {
  bilibiliFavoriteCount,
  listBilibiliVideos,
  setBilibiliFavorite,
  type BilibiliSort,
  type BilibiliVideo,
  type BilibiliVideoQuery,
} from '../api/bilibili'

type Filters = { keyword: string; channelId: string; day: string; sort: BilibiliSort }
const empty: Filters = { keyword: '', channelId: '', day: '', sort: 'published' }

export function useBilibiliLibrary(favoritesOnly: Ref<boolean>) {
  const catalog = ref<BilibiliVideo[]>([])
  const results = ref<BilibiliVideo[]>([])
  const catalogReady = ref(false)
  const catalogLoading = ref(false)
  const resultsLoading = ref(false)
  const catalogError = ref('')
  const resultsError = ref('')
  const libraryFilters = reactive({ ...empty })
  const favoriteFilters = reactive({ ...empty })
  const filters = computed(() => (favoritesOnly.value ? favoriteFilters : libraryFilters))
  const selected = ref('')
  const selectedPart = ref(1)
  const revision = ref(0)
  const favoriteCount = ref<number | null>(null)
  const favoriteCountError = ref('')
  const favoriteError = ref('')
  const saving = ref(new Set<string>())
  let catalogRequest = 0
  let resultsRequest = 0
  let countRequest = 0
  let timer: ReturnType<typeof setTimeout> | undefined
  const query = computed<BilibiliVideoQuery | undefined>(() => {
    const { keyword, channelId, day, sort } = filters.value
    if (!favoritesOnly.value && !keyword.trim() && !channelId && !day && sort === 'published')
      return
    return {
      keyword: keyword.trim() || null,
      channelId: channelId || null,
      ...(day ? { fromDate: day, toDate: day } : {}),
      sort,
      favoritesOnly: favoritesOnly.value,
    }
  })
  async function listAll(query: BilibiliVideoQuery, current: () => boolean) {
    const all: BilibiliVideo[] = []
    for (let offset = 0; current(); offset += 100) {
      const page = await listBilibiliVideos({ ...query, limit: 100, offset })
      all.push(...page)
      if (page.length < 100) break
    }
    return all
  }
  async function refreshCatalog() {
    const token = ++catalogRequest
    catalogLoading.value = true
    catalogError.value = ''
    try {
      const rows = await listAll({}, () => token === catalogRequest)
      if (token === catalogRequest) {
        catalog.value = rows
        catalogReady.value = true
      }
    } catch (e) {
      if (token === catalogRequest) catalogError.value = `无法读取视频素材：${e}`
    } finally {
      if (token === catalogRequest) catalogLoading.value = false
    }
  }
  function requestResults(clear: boolean, delay = 0) {
    clearTimeout(timer)
    const token = ++resultsRequest
    const filter = query.value
    resultsError.value = ''
    resultsLoading.value = !!filter
    if (clear) results.value = []
    if (!filter) return
    const run = async () => {
      try {
        const rows = await listAll(filter, () => token === resultsRequest)
        if (token === resultsRequest) results.value = rows
      } catch (e) {
        if (token === resultsRequest) resultsError.value = `无法筛选视频：${e}`
      } finally {
        if (token === resultsRequest) resultsLoading.value = false
      }
    }
    if (delay) timer = setTimeout(() => void run(), delay)
    else void run()
  }
  watch(query, (value, previous) =>
    requestResults(true, value?.keyword && value.keyword !== previous?.keyword ? 250 : 0),
  )
  const videos = computed(() => (query.value ? results.value : catalog.value))
  const loading = computed(() => (query.value ? resultsLoading.value : catalogLoading.value))
  const error = computed(() => (query.value ? resultsError.value : catalogError.value))
  const days = computed(() => {
    const counts = new Map<string, number>()
    for (const v of catalog.value)
      counts.set(v.publishedDate, (counts.get(v.publishedDate) ?? 0) + 1)
    return [...counts].sort((a, b) => b[0].localeCompare(a[0]))
  })
  const channels = computed(() => {
    const counts = new Map<string, { id: string; name: string; count: number }>()
    for (const v of catalog.value) {
      const prior = counts.get(v.channelId)
      if (prior) prior.count++
      else counts.set(v.channelId, { id: v.channelId, name: v.channelName, count: 1 })
    }
    return [...counts.values()].sort((a, b) => a.name.localeCompare(b.name, 'zh-CN'))
  })
  async function refreshFavoriteCount() {
    const token = ++countRequest
    favoriteCountError.value = ''
    try {
      const count = await bilibiliFavoriteCount()
      if (token === countRequest) favoriteCount.value = count
    } catch (e) {
      if (token === countRequest) favoriteCountError.value = `无法读取 B 站收藏数：${e}`
    }
  }
  function refresh() {
    revision.value++
    void refreshCatalog()
    requestResults(false)
    void refreshFavoriteCount()
  }
  function resetFilters(channelId = '', day = '') {
    Object.assign(filters.value, { ...empty, channelId, day })
    refresh()
  }
  async function toggleFavorite(video: BilibiliVideo) {
    const id = video.bvid
    if (saving.value.has(id)) return
    saving.value.add(id)
    favoriteError.value = ''
    const enabled = !video.favorite
    try {
      await setBilibiliFavorite(id, enabled)
      video.favorite = enabled
      for (const list of [catalog.value, results.value]) {
        const target = list.find(item => item.bvid === id)
        if (target) target.favorite = enabled
      }
      if (favoritesOnly.value && !enabled)
        results.value = results.value.filter(item => item.bvid !== id)
      await refreshFavoriteCount()
      return enabled
    } catch (e) {
      favoriteError.value = `个人收藏未保存：${e}`
    } finally {
      saving.value.delete(id)
    }
  }
  onScopeDispose(() => {
    clearTimeout(timer)
    catalogRequest++
    resultsRequest++
    countRequest++
  })
  return {
    catalog,
    catalogReady,
    channels,
    days,
    error,
    loading,
    videos,
    filters,
    favoritesOnly,
    selected,
    selectedPart,
    revision,
    favoriteCount,
    favoriteCountError,
    favoriteError,
    saving,
    refresh,
    resetFilters,
    toggleFavorite,
  }
}
