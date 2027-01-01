type TranscriptSegment = {
  startMs: number | null
  endMs: number | null
  text: string
  append: boolean
  offsets: { offsetMs: number; text: string }[]
}

const pad = (value: number) => String(value).padStart(2, '0')

const avatarColors = ['#924407', '#126258', '#8e3566', '#344785', '#6553a0'] as const

export function videoChannelAvatar(channelId: string, channelName: string) {
  let colorIndex = 0
  for (let i = 0; i < channelId.length; i++) {
    colorIndex = (colorIndex * 31 + channelId.charCodeAt(i)) % avatarColors.length
  }
  return { initial: Array.from(channelName)[0] ?? '', background: avatarColors[colorIndex] }
}

export const videoMetricLabels = {
  views: '播放',
  likes: '点赞',
  comments: '评论',
}

export function formatVideoObservation(ms: number) {
  const date = new Date(ms)
  const day = `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`
  return `${day} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`
}

export function formatVideoDuration(ms: number, transcript = false) {
  const seconds = Math.floor(ms / 1000)
  const hours = Math.floor(seconds / 3600)
  const clock = `${pad(Math.floor(seconds / 60) % 60)}:${pad(seconds % 60)}`
  if (!transcript) return hours ? `${pad(hours)}:${clock}` : clock
  const fraction = ms % 1000
  return `${pad(hours)}:${clock}${fraction ? `.${String(fraction).padStart(3, '0')}` : ''}`
}

export function formatVideoCount(value?: string | null) {
  return value?.replace(/\B(?=(\d{3})+(?!\d))/g, ',') ?? '—'
}

export function videoTranscriptLines(text: string, segments: TranscriptSegment[]) {
  const lines: { text: string; segments: TranscriptSegment[] }[] = []
  let cursor = 0
  function addUntimed(part: string) {
    if (!part) return
    const previous = lines.at(-1)
    if (previous && !part.trim()) previous.text += part
    else lines.push({ text: part, segments: [] })
  }
  for (const segment of segments) {
    if (!segment.text) continue
    const position = text.indexOf(segment.text, cursor)
    if (position < 0) continue
    const previous = lines.at(-1)
    if (segment.append && previous && position === cursor) {
      previous.text += segment.text
      previous.segments.push(segment)
    } else {
      addUntimed(text.slice(cursor, position))
      lines.push({ text: segment.text, segments: [segment] })
    }
    cursor = position + segment.text.length
  }
  addUntimed(text.slice(cursor))
  return lines
}

export function videoSegmentTiming(segment: TranscriptSegment) {
  const end = segment.endMs == null ? [] : [`结束 ${formatVideoDuration(segment.endMs, true)}`]
  return (
    end
      .concat(
        segment.offsets.map(word => `+${formatVideoDuration(word.offsetMs, true)} ${word.text}`),
      )
      .join('\n') || undefined
  )
}

export function videoSearchSpans(text: string, query: string): [number, number][] {
  const terms = query.trim().split(/\s+/).filter(Boolean)
  if (!terms.length) return []
  const escaped = terms
    .sort((a, b) => b.length - a.length)
    .map(term => term.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'))
  const spans: [number, number][] = []
  let offset = 0
  let previousEnd = 0
  for (const match of text.matchAll(new RegExp(escaped.join('|'), 'giu'))) {
    const start = offset + Array.from(text.slice(previousEnd, match.index)).length
    offset = start + Array.from(match[0]).length
    previousEnd = match.index + match[0].length
    spans.push([start, offset])
  }
  return spans
}
