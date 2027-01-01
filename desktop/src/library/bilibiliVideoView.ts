import type { BilibiliVideo } from '../api/bilibili'

export function bilibiliCollectionBadge(
  video: Pick<BilibiliVideo, 'partCount' | 'collectedParts'>,
) {
  if (video.partCount <= 1) return null
  return video.collectedParts === 0
    ? { uncollected: true, text: `选集 · ${video.partCount}集` }
    : { uncollected: false, text: `选集 · 已采 ${video.collectedParts}/${video.partCount}` }
}

/** Counts arrive as decimal strings; do not round large counters through Number. */
export function formatBilibiliCount(value?: string | null) {
  if (value == null) return '—'
  const count = BigInt(value)
  if (count < 10000n) return count.toLocaleString('zh-CN')
  const tenths = (count + 500n) / 1000n
  return `${tenths / 10n}${tenths % 10n ? `.${tenths % 10n}` : ''}万`
}
