import { computed, nextTick, onScopeDispose, shallowRef, watch, type Ref } from 'vue'
import type { YoutubeVideo } from '../api/youtube'
import { RowHeights, type RowAnchor } from './xVirtualRows'

export function useYoutubeGrid(
  gallery: Ref<HTMLElement | undefined>,
  videos: Ref<YoutubeVideo[]>,
  active: () => boolean,
) {
  const range = shallowRef({ start: 0, end: 0, above: 0, below: 0 })
  const tiles = computed(() => videos.value.slice(range.value.start, range.value.end))
  const indices = computed(() => new Map(videos.value.map((v, index) => [v.id, index])))
  let rows = new RowHeights([], () => 0)
  let columns = 0
  let width = 0
  let gap = 0
  let top = 0
  let anchor: RowAnchor | undefined
  let version = 0
  let opened: { id: string; width: number; height: number; offset: number } | undefined

  // Keep the video ID, not the first ID of each successive regrouping: resizing
  // 3 → 4 → 3 columns must not walk backwards through the list.
  function rowAnchor() {
    if (!anchor) return
    const index = indices.value.get(anchor.key)
    if (index === undefined) return
    const key = rows.keys[Math.floor(index / columns)]
    if (
      opened?.id === anchor.key &&
      opened.width === width &&
      opened.height === gallery.value?.clientHeight
    )
      return { key, edge: 'top' as const, offset: opened.offset }
    return { ...anchor, key }
  }

  function remember(id: string) {
    const index = indices.value.get(id)
    if (index === undefined || !gallery.value) return
    const row = Math.floor(index / columns)
    const offset = rows.offset(row) - top
    opened = { id, width, height: gallery.value.clientHeight, offset }
    anchor = { key: id, edge: 'center', offset: offset + rows.size(row) / 2 }
  }

  function restore(id: string) {
    if (opened?.id !== id) anchor = { key: id, edge: 'nearest', offset: 0 }
  }

  async function layout(replace = false) {
    const el = gallery.value
    if (!active() || !el || !el.clientWidth || !el.clientHeight) return
    const run = ++version
    const css = getComputedStyle(el)
    // The browser resolves auto-fill and both narrow-window media queries.
    const tracks = css.gridTemplateColumns.split(' ')
    const height = el.clientHeight - parseFloat(css.paddingTop) - parseFloat(css.paddingBottom)
    if (height <= 0) return
    gap = parseFloat(css.rowGap)
    if (replace || columns !== tracks.length) {
      const old = rows
      const reuse = columns === tracks.length && replace
      columns = tracks.length
      const keys = Array.from(
        { length: Math.ceil(videos.value.length / columns) },
        (_, i) => videos.value[i * columns].id,
      )
      const estimate = (parseFloat(tracks[0]) * 9) / 16 + 98 + gap
      rows = new RowHeights(keys, i => (reuse && old.keys[i] === keys[i] ? old.size(i) : estimate))
    }
    width = el.clientWidth
    const target = rowAnchor()
    // Include the trailing gap in the coordinate system, not in the last CSS row.
    for (;;) {
      const scroll = rows.scrollTo(target, top, height + gap)
      const count = rows.keys.length
      const first = Math.max(0, rows.indexAt(scroll) - 1)
      const end = Math.min(count, rows.indexAt(scroll + height) + 2)
      const above = first ? rows.offset(first) - gap : 0
      const below = end < count ? rows.offset(count) - rows.offset(end) - gap : 0
      const prev = range.value
      if (
        prev.start !== first * columns ||
        prev.end !== end * columns ||
        prev.above !== above ||
        prev.below !== below
      ) {
        range.value = { start: first * columns, end: end * columns, above, below }
        await nextTick()
        if (run !== version || el !== gallery.value || !active()) return
      }
      // Grid stretches each tile to the tallest card in its row, including wrapped titles.
      const cards = el.querySelectorAll<HTMLElement>('.tile')
      let changed = false
      for (let i = 0; i < cards.length; i += columns) {
        const size = cards[i].getBoundingClientRect().height
        if (size && rows.setSize(first + i / columns, size + gap)) changed = true
      }
      if (changed) continue
      if (Math.abs(el.scrollTop - scroll) > 0.5) el.scrollTop = scroll
      top = el.scrollTop
      return
    }
  }

  function onScroll() {
    const el = gallery.value
    if (!active() || !el || !el.clientHeight || el.clientWidth !== width || el.scrollTop === top)
      return
    top = el.scrollTop
    opened = undefined
    anchor = rows.anchorAt(top, el.clientHeight)
    void layout()
  }
  function reset() {
    opened = undefined
    anchor = undefined
    top = 0
    void nextTick(() => layout())
  }
  const observer = new ResizeObserver(() => void layout())
  watch(
    gallery,
    el => {
      observer.disconnect()
      if (el) observer.observe(el)
    },
    { flush: 'post' },
  )
  watch([gallery, active, videos], () => void layout(true), { flush: 'post' })
  onScopeDispose(() => {
    version++
    observer.disconnect()
  })
  return { range, tiles, remember, restore, reset, onScroll }
}
