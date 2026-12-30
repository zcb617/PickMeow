export type RowAnchor = {
  key: string
  edge: 'top' | 'center' | 'nearest'
  offset: number
}

export type RowSlot =
  { type: 'row'; index: number; key: string } | { type: 'space'; height: number; key: string }

// Prefix sums with O(log n) lookup and updates. A row resize never rebuilds the
// heights of the rows below it. Only replacing the ordered dataset rebuilds the index.
export class RowHeights {
  private readonly sizes: number[]
  private readonly tree: Float64Array
  private readonly indices = new Map<string, number>()
  readonly keys: readonly string[]

  constructor(keys: string[], estimate: (index: number) => number) {
    this.keys = keys
    this.sizes = keys.map((key, index) => {
      this.indices.set(key, index)
      return estimate(index)
    })
    this.tree = new Float64Array(keys.length + 1)
    for (let i = 1; i <= keys.length; i++) {
      this.tree[i] += this.sizes[i - 1]
      const parent = i + (i & -i)
      if (parent <= keys.length) this.tree[parent] += this.tree[i]
    }
  }

  indexOf(key: string) {
    return this.indices.get(key) ?? -1
  }

  size(index: number) {
    return this.sizes[index]
  }

  offset(index: number) {
    let sum = 0
    for (let i = index; i > 0; i -= i & -i) sum += this.tree[i]
    return sum
  }

  setSize(index: number, height: number) {
    const delta = height - this.sizes[index]
    if (!delta) return false
    this.sizes[index] = height
    for (let i = index + 1; i < this.tree.length; i += i & -i) this.tree[i] += delta
    return true
  }

  indexAt(offset: number) {
    const count = this.keys.length
    if (!count) return -1
    let index = 0
    let sum = 0
    for (let bit = 2 ** Math.floor(Math.log2(count)); bit >= 1; bit >>= 1) {
      const next = index + bit
      if (next <= count && sum + this.tree[next] <= offset) {
        index = next
        sum += this.tree[next]
      }
    }
    return Math.min(index, count - 1)
  }

  anchorAt(top: number, height: number, selected?: string): RowAnchor | undefined {
    if (selected !== undefined) {
      const index = this.indexOf(selected)
      if (index >= 0) {
        const start = this.offset(index)
        const size = this.size(index)
        if (start < top + height && start + size > top) {
          return { key: selected, edge: 'center', offset: start + size / 2 - top }
        }
      }
    }
    const index = this.indexAt(top)
    if (index >= 0) return { key: this.keys[index], edge: 'top', offset: this.offset(index) - top }
  }

  scrollTo(anchor: RowAnchor | undefined, top: number, viewportHeight: number) {
    const index = anchor ? this.indexOf(anchor.key) : -1
    if (anchor && index >= 0) {
      const start = this.offset(index)
      const size = this.size(index)
      if (anchor.edge === 'top') {
        // If the clipped part is now taller than the row, keep its last pixel visible.
        top = start - Math.max(1 - size, anchor.offset)
      } else if (size >= viewportHeight) {
        top = start
      } else if (anchor.edge === 'center') {
        const center = Math.min(viewportHeight - size / 2, Math.max(size / 2, anchor.offset))
        top = start + size / 2 - center
      } else {
        top = Math.min(start, Math.max(top, start + size - viewportHeight))
      }
    }
    return Math.max(0, Math.min(top, this.offset(this.keys.length) - viewportHeight))
  }

  window(top: number, height: number, buffer: number, pinnedKey?: string) {
    const slots: RowSlot[] = []
    if (!this.keys.length) return slots
    const start = this.indexAt(Math.max(0, top - buffer))
    const end = this.indexAt(top + height + buffer) + 1
    const pinned = pinnedKey === undefined ? -1 : this.indexOf(pinnedKey)
    let next = 0
    const addSpace = (until: number) => {
      if (next < until) {
        slots.push({
          type: 'space',
          key: `space:${next}`,
          height: this.offset(until) - this.offset(next),
        })
        next = until
      }
    }
    const addRow = (index: number) => {
      addSpace(index)
      slots.push({ type: 'row', key: this.keys[index], index })
      next++
    }
    if (pinned >= 0 && pinned < start) addRow(pinned)
    for (let index = start; index < end; index++) addRow(index)
    if (pinned >= end) addRow(pinned)
    addSpace(this.keys.length)
    return slots
  }
}
