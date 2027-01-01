import type { Row, ShortPost } from '../api/library'

export type LibraryRow = Row | ReturnType<typeof shortPostRow>

export const displayHandle = (handle: string) => (handle.startsWith('@') ? handle : `@${handle}`)

export function displayDate(ms: number) {
  const offset = new Date(ms).getTimezoneOffset() * 60_000
  const local = new Date(ms - offset)
  return Number.isNaN(local.getTime()) ? null : local.toISOString().slice(0, -1)
}

export function shortPostRow(post: ShortPost) {
  const { name, handle } = post.content.author
  return {
    id: post.id,
    author: name || displayHandle(handle),
    handle: displayHandle(handle),
    published: displayDate(post.publishedMs),
    favorite: post.favorite,
    ...post.metrics,
    post,
  }
}

export function matchesShortPost(post: ShortPost, terms: string[]) {
  const field = [
    post.content.text,
    post.content.author.name,
    displayHandle(post.content.author.handle),
    ...post.quotes.flatMap(quote => [
      quote.text,
      quote.author.name,
      displayHandle(quote.author.handle),
    ]),
    ...post.reposters.flatMap(author => [author.name, displayHandle(author.handle)]),
  ]
    .join('\n')
    .toLowerCase()
  return terms.every(term => field.includes(term))
}
