import type { Row, SearchHit } from '../api/library'
import type { LibraryRow } from './shortPostView'

export const articleMetrics = {
  views: '浏览',
  likes: '点赞',
  bookmarks: '公开收藏',
  replies: '回复',
  reposts: '转发',
}
export type ArticleSort = keyof typeof articleMetrics | 'published'

export function formatArticleMetric(value: Row['views']) {
  if (value === null) return '未知'
  return (typeof value === 'string' ? BigInt(value) : value).toLocaleString('zh-CN')
}

function compareIntegers(a: SearchHit['rank'], b: SearchHit['rank']) {
  if (typeof a === 'number' && typeof b === 'number') return a - b
  const x = BigInt(a),
    y = BigInt(b)
  return x < y ? -1 : x > y ? 1 : 0
}

export function compareArticles(
  a: LibraryRow,
  b: LibraryRow,
  sort: ArticleSort,
  descending: boolean,
  matches: ReadonlyMap<string, SearchHit> | null,
) {
  const rank = compareIntegers(matches?.get(a.id)?.rank ?? 0, matches?.get(b.id)?.rank ?? 0)
  if (rank) return rank
  const value = (row: LibraryRow) => {
    if (sort !== 'published') return row[sort]
    if ('post' in row) return row.post.publishedMs
    return row.published ? Date.parse(row.published) : null
  }
  const x = value(a),
    y = value(b)
  if (x === null || y === null) return Number(x === null) - Number(y === null)
  return descending ? compareIntegers(y, x) : compareIntegers(x, y)
}
