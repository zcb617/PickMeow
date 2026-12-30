import { computed, onScopeDispose, reactive, ref, watch, type Ref } from 'vue'
import {
  listYoutubeVideos,
  setYoutubeFavorite,
  youtubeChannelId,
  youtubeFavoriteCount,
  type YoutubeVideo,
  type YoutubeVideoQuery,
} from '../api/youtube'

async function listAll(query: YoutubeVideoQuery, isCurrent: () => boolean) {
  const limit = 100
  const videos: YoutubeVideo[] = []
  for (let offset = 0; isCurrent(); offset += limit) {
    const page = await listYoutubeVideos({ ...query, limit, offset })
    videos.push(...page)
    if (page.length < limit) break
  }
  return videos
}

export type YoutubeVideoSort = NonNullable<YoutubeVideoQuery['sort']>

type VideoFilters = {
  keyword: string
  day: string
  channelId: string
  followId: number | null
  sort: YoutubeVideoSort
}
const emptyFilters: VideoFilters = {
  keyword: '',
  day: '',
  channelId: '',
  followId: null,
  sort: 'published',
}

type FilteredRequest = { query: YoutubeVideoQuery; followId: number | null }

export function useYoutubeLibrary(favoritesOnly: Ref<boolean>) {
  const catalog = ref<YoutubeVideo[]>([])
  const results = ref<YoutubeVideo[]>([])
  const catalogLoading = ref(false)
  const resultsLoading = ref(false)
  const catalogError = ref('')
  const resultsError = ref('')
  const libraryFilters = reactive({ ...emptyFilters })
  const favoriteFilters = reactive({ ...emptyFilters })
  const filters = computed(() => (favoritesOnly.value ? favoriteFilters : libraryFilters))
  const favoriteCount = ref<number | null>(null)
  const favoriteCountError = ref('')
  const favoriteError = ref('')
  const saving = ref(new Set<string>())
  let favoriteCountRequest = 0
  const selected = ref('')
  let catalogRequest = 0
  let resultsRequest = 0
  let searchTimer: ReturnType<typeof setTimeout> | undefined

  const filteredRequest = computed<FilteredRequest | undefined>(() => {
    const keyword = filters.value.keyword.trim()
    const { day, channelId, followId, sort } = filters.value
    if (
      !favoritesOnly.value &&
      !keyword &&
      !day &&
      !channelId &&
      followId == null &&
      sort === 'published'
    )
      return
    return {
      followId,
      query: {
        keyword: keyword || null,
        channelId: channelId || null,
        ...(day ? { fromDate: day, toDate: day } : {}),
        sort,
        ...(favoritesOnly.value ? { favoritesOnly: true } : {}),
      },
    }
  })
  const catalogReady = ref(false)
  async function refreshCatalog() {
    const request = ++catalogRequest
    catalogLoading.value = true
    catalogError.value = ''
    try {
      const videos = await listAll({}, () => request === catalogRequest)
      if (request === catalogRequest) {
        catalog.value = videos
        catalogReady.value = true
      }
    } catch (e) {
      if (request === catalogRequest) catalogError.value = `无法读取视频素材：${e}`
    } finally {
      if (request === catalogRequest) catalogLoading.value = false
    }
  }
  async function refreshResults(request: number, filter: FilteredRequest) {
    try {
      const { followId, query } = filter
      const isCurrent = () => request === resultsRequest
      let channelId = query.channelId
      if (followId != null) {
        channelId = await youtubeChannelId(followId)
        if (!isCurrent()) return
        if (!channelId) {
          results.value = []
          return
        }
      }
      const videos = await listAll({ ...query, channelId }, isCurrent)
      if (isCurrent()) results.value = videos
    } catch (e) {
      if (request === resultsRequest) resultsError.value = `无法筛选视频：${e}`
    } finally {
      if (request === resultsRequest) resultsLoading.value = false
    }
  }
  function requestResults(clear: boolean, delay = 0) {
    clearTimeout(searchTimer)
    const request = ++resultsRequest
    const filter = filteredRequest.value
    resultsError.value = ''
    resultsLoading.value = !!filter
    if (clear) results.value = []
    if (!filter) return
    if (delay) searchTimer = setTimeout(() => void refreshResults(request, filter), delay)
    else void refreshResults(request, filter)
  }
  // 重复进入同一列表时，筛选条件不变，也要重新读取已入库的视频。
  const resetRevision = ref(0)
  watch([filteredRequest, resetRevision], ([value, revision], [previous, lastRevision]) => {
    if (!value || (revision !== lastRevision && (!favoritesOnly.value || !catalogReady.value)))
      void refreshCatalog()
    const keywordChanged =
      value?.query.keyword !== previous?.query.keyword && !!value?.query.keyword
    requestResults(true, keywordChanged ? 250 : 0)
  })
  onScopeDispose(() => {
    clearTimeout(searchTimer)
    catalogRequest++
    resultsRequest++
    favoriteCountRequest++
  })

  const videos = computed(() => (filteredRequest.value ? results.value : catalog.value))
  const loading = computed(() =>
    filteredRequest.value ? resultsLoading.value : catalogLoading.value,
  )
  const error = computed(() => (filteredRequest.value ? resultsError.value : catalogError.value))
  const days = computed(() => {
    const counts = new Map<string, number>()
    for (const video of catalog.value) {
      const day = video.publishedDate
      counts.set(day, (counts.get(day) ?? 0) + 1)
    }
    return [...counts]
  })
  const channels = computed(() => {
    const channels = new Map<string, { id: string; name: string; count: number }>()
    for (const video of catalog.value) {
      const existing = channels.get(video.channelId)
      if (existing) existing.count++
      else channels.set(video.channelId, { id: video.channelId, name: video.channelName, count: 1 })
    }
    return [...channels.values()].sort((a, b) => a.name.localeCompare(b.name, 'zh-CN'))
  })
  function refresh() {
    void refreshCatalog()
    requestResults(false)
    void refreshFavoriteCount()
  }
  function resetFilters(channelId = '', day = '') {
    Object.assign(filters.value, { ...emptyFilters, day, channelId })
    resetRevision.value++
  }

  async function refreshFavoriteCount() {
    const request = ++favoriteCountRequest
    favoriteCountError.value = ''
    try {
      const count = await youtubeFavoriteCount()
      if (request === favoriteCountRequest) favoriteCount.value = count
    } catch (e) {
      if (request === favoriteCountRequest) favoriteCountError.value = `无法读取视频收藏数：${e}`
    }
  }
  async function toggleFavorite(video: YoutubeVideo) {
    const { id } = video
    if (saving.value.has(id)) return
    saving.value.add(id)
    favoriteError.value = ''
    const enabled = !video.favorite
    try {
      await setYoutubeFavorite(id, enabled)
      video.favorite = enabled
      for (const list of [catalog.value, results.value]) {
        const existing = list.find(item => item.id === id)
        if (existing) existing.favorite = enabled
      }
      if (favoritesOnly.value && !enabled)
        results.value = results.value.filter(item => item.id !== id)
      refresh()
      return enabled
    } catch (e) {
      favoriteError.value = `个人收藏未保存：${e}`
    } finally {
      saving.value.delete(id)
    }
  }

  return {
    catalog,
    catalogReady,
    channels,
    days,
    error,
    favoriteCount,
    favoriteCountError,
    favoriteError,
    favoritesOnly,
    filters,
    loading,
    refresh,
    resetFilters,
    saving,
    selected,
    toggleFavorite,
    videos,
  }
}
