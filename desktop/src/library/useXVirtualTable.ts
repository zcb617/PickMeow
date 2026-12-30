import { nextTick, onBeforeUnmount, onMounted, shallowRef, watch, type Ref } from 'vue'
import { RowHeights, type RowAnchor, type RowSlot } from './xVirtualRows'

type Viewport = { top: number; height: number; width: number }
const buffer = 280

export function useXVirtualTable(
  grid: Ref<HTMLElement | undefined>,
  head: Ref<HTMLTableSectionElement | undefined>,
  active: () => boolean,
  selectedKey: () => string | undefined,
) {
  const slots = shallowRef<RowSlot[]>([])
  const elements = new Map<string, HTMLTableRowElement>()
  let heights = new RowHeights([], () => 0)
  let lastView: Viewport | undefined
  let pending: RowAnchor | 'reset' | undefined
  let resizing: { anchor?: RowAnchor; changed: boolean; finishing: boolean } | undefined
  let observer: ResizeObserver | undefined
  let generation = 0

  function viewport(): Viewport | undefined {
    if (!grid.value || !head.value || !active()) return
    const { scrollTop: top, clientWidth: width, clientHeight } = grid.value
    const height = clientHeight - head.value.getBoundingClientRect().height
    if (width && height > 0) return { top, height, width }
  }

  function rowRef(key: string, value: unknown) {
    const previous = elements.get(key)
    if (previous === value) return
    if (previous) observer?.unobserve(previous)
    if (value instanceof HTMLTableRowElement) {
      elements.set(key, value)
      observer?.observe(value, { box: 'border-box' })
    } else {
      elements.delete(key)
    }
  }

  function measure() {
    let changed = false
    // Read only mounted rows. Heights from any earlier width outside this window
    // are estimates, not a reason to skip measuring a row when it mounts again.
    for (const [key, element] of elements) {
      const index = heights.indexOf(key)
      if (index < 0) continue
      const height = element.getBoundingClientRect().height
      if (height > 0 && heights.setSize(index, height)) changed = true
    }
    return changed
  }

  function draw(top: number, height: number, pin?: string) {
    const window = heights.window(top, height, buffer, pin)
    const previous = slots.value
    if (
      previous.length === window.length &&
      previous.every((old, i) => {
        const slot = window[i]
        return (
          old.key === slot.key &&
          (slot.type === 'row'
            ? old.type === 'row' && old.index === slot.index
            : old.type === 'space' && old.height === slot.height)
        )
      })
    )
      return false
    slots.value = window
    return true
  }

  // This is the only writer of vertical scroll position. First patch the native
  // table's spacers, then scroll against its new extent, and measure any new rows.
  function reconcile(forceAnchor?: RowAnchor, replacing = false) {
    const frame = viewport()
    if (!frame || !grid.value) return
    const element = grid.value
    const run = ++generation
    const before = lastView ?? frame
    const request = pending
    const drag = resizing?.changed ? resizing : undefined
    const anchor =
      forceAnchor ??
      (typeof request === 'object' ? request : undefined) ??
      drag?.anchor ??
      heights.anchorAt(
        before.top,
        before.height,
        before.width !== frame.width ? selectedKey() : undefined,
      )
    if (!replacing) measure()

    function settle(view: Viewport, passes: number) {
      const top = request === 'reset' ? 0 : heights.scrollTo(anchor, view.top, view.height)
      const patched = draw(top, view.height, drag?.anchor?.key)
      const apply = () => {
        if (run !== generation || !active()) return
        if (request === 'reset') element.scrollLeft = 0
        if (Math.abs(element.scrollTop - top) > 0.5) element.scrollTop = top
        const actual = viewport()
        if (!actual) return
        lastView = actual
        if (passes && (patched || replacing) && measure()) {
          settle(actual, passes - 1)
          return
        }
        if (pending === request) pending = undefined
        if (resizing === drag && drag?.finishing) resizing = undefined
      }
      if (patched || replacing) void nextTick(apply)
      else apply()
    }
    settle(frame, 2)
  }

  function replace(keys: string[], estimate: (index: number) => number, keepEstimates: boolean) {
    const previous = heights
    if (!resizing && !pending && lastView) {
      pending = previous.anchorAt(lastView.top, lastView.height)
    }
    heights = new RowHeights(keys, index => {
      const old = keepEstimates ? previous.indexOf(keys[index]) : -1
      return old >= 0 ? previous.size(old) : estimate(index)
    })
    if (viewport()) reconcile(undefined, true)
    else draw(lastView?.top ?? 0, lastView?.height ?? 500)
  }

  function onScroll() {
    const frame = viewport()
    if (!frame || (lastView && Math.abs(frame.top - lastView.top) < 1)) return
    if (lastView && frame.width !== lastView.width) {
      reconcile()
      return
    }
    // A real scroll during resizing adopts the position the user just chose.
    const anchor = heights.anchorAt(
      frame.top,
      frame.height,
      resizing?.changed ? selectedKey() : undefined,
    )
    if (resizing) resizing.anchor = heights.anchorAt(frame.top, frame.height, selectedKey())
    pending = undefined
    reconcile(anchor)
  }

  function beginResize() {
    const frame = viewport()
    const element = grid.value
    if (!frame || !element) return
    measure()
    const key = selectedKey()
    const row = key === undefined ? undefined : elements.get(key)
    let anchor = heights.anchorAt(frame.top, frame.height)
    if (key !== undefined && row) {
      const bounds = row.getBoundingClientRect()
      const top =
        bounds.top -
        element.getBoundingClientRect().top -
        element.clientTop -
        (element.clientHeight - frame.height)
      if (top < frame.height && top + bounds.height > 0) {
        anchor = { key, edge: 'center', offset: top + bounds.height / 2 }
      }
    }
    resizing = { anchor, changed: false, finishing: false }
  }

  function resize(finishing: boolean, changed = true) {
    if (resizing) {
      resizing.changed ||= changed
      if (finishing && !resizing.changed) resizing = undefined
      else resizing.finishing = finishing
    }
    if (resizing || changed) reconcile()
  }

  function resetScroll() {
    pending = 'reset'
    // Sort/filter/tab changes reach the child in the same Vue update. Do not
    // restore the old first row if its index changes in that update.
    void nextTick(() => {
      if (pending === 'reset') reconcile()
    })
  }

  function reveal(key: string) {
    if (!viewport() || heights.indexOf(key) < 0) return
    pending = { key, edge: 'nearest', offset: 0 }
    reconcile()
  }

  watch(active, visible => {
    if (!visible) {
      if (!pending && lastView) pending = heights.anchorAt(lastView.top, lastView.height)
      resizing = undefined
      ++generation
    } else {
      // v-show can preserve scrollTop, but not measurements taken while hidden.
      void nextTick(() => reconcile())
    }
  })
  onMounted(() => {
    observer = new ResizeObserver(() => reconcile())
    if (grid.value) observer.observe(grid.value)
    if (head.value) observer.observe(head.value, { box: 'border-box' })
    for (const row of elements.values()) observer.observe(row, { box: 'border-box' })
    reconcile()
  })
  onBeforeUnmount(() => {
    ++generation
    observer?.disconnect()
  })

  return {
    slots,
    rowRef,
    replace,
    onScroll,
    beginResize,
    resize,
    resetScroll,
    reveal,
  }
}
