import { computed, reactive, ref, watch, type Ref } from 'vue'
import { searchArticles, type SearchHit } from '../api/library'
import { matchesShortPost, type LibraryRow } from './shortPostView'

const empty = { query: '', day: '', author: '', status: '', favorites: false }
export const dayOf = (row: LibraryRow) => row.published?.slice(0, 10) ?? '时间未知'

export function groupAuthors(rows: LibraryRow[]) {
  const groups = new Map<string, { name: string; handle: string; count: number }>()
  for (const row of rows) {
    const handle = row.handle.toLowerCase()
    const group = groups.get(handle)
    if (group) group.count++
    else groups.set(handle, { name: row.author, handle, count: 1 })
  }
  return [...groups.values()].sort((a, b) => a.name.localeCompare(b.name, 'zh'))
}

export function groupDays(rows: LibraryRow[]) {
  const groups = new Map<string, number>()
  for (const row of rows) {
    const day = dayOf(row)
    groups.set(day, (groups.get(day) ?? 0) + 1)
  }
  return [...groups].sort(([a], [b]) => {
    if (a === '时间未知' || b === '时间未知')
      return Number(a === '时间未知') - Number(b === '时间未知')
    return b.localeCompare(a)
  })
}

export function useFilters(rows: Ref<LibraryRow[]>, selected: Ref<string>, short: Ref<boolean>) {
  const filters = reactive({ ...empty })
  const matches = ref<Map<string, SearchHit> | null>(null)
  const searching = ref(false)
  const searchError = ref('')

  // Invalidate both queued and in-flight searches on a new query.
  watch([() => filters.query.trim(), rows, short], ([query, , isShort], _, cleanup) => {
    searchError.value = ''
    searching.value = !!query && !isShort
    if (!query || isShort) {
      matches.value = null
      return
    }
    let stale = false
    const timer = window.setTimeout(async () => {
      try {
        const hits = await searchArticles(query)
        if (!stale) matches.value = new Map(hits.map(hit => [hit.id, hit]))
      } catch (err) {
        if (!stale) {
          matches.value = new Map()
          searchError.value = `检索失败：${err}`
        }
      } finally {
        if (!stale) searching.value = false
      }
    }, 140)
    cleanup(() => {
      stale = true
      clearTimeout(timer)
    })
  })

  const authors = computed(() => groupAuthors(rows.value))
  const terms = computed(() => filters.query.trim().toLowerCase().split(/\s+/).filter(Boolean))
  const filtered = computed(() =>
    rows.value.filter(row => {
      if (filters.day && dayOf(row) !== filters.day) return false
      if (filters.author && row.handle.toLowerCase() !== filters.author) return false
      if ('post' in row) return !terms.value.length || matchesShortPost(row.post, terms.value)
      if (filters.favorites && !row.favorite) return false
      if (matches.value && !matches.value.has(row.id)) return false
      // Keep the repaired selection in place until the reader moves on or resets filters.
      if (filters.status === 'missing') return row.missing > 0 || row.id === selected.value
      if (filters.status === 'complete') return row.state === 'full' && !row.missing
      return !filters.status || filters.status === row.state
    }),
  )

  function clearFilters() {
    Object.assign(filters, empty)
  }
  return {
    filters,
    authors,
    filtered,
    matches,
    searching,
    searchError,
    clearFilters,
  }
}
