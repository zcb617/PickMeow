import { Channel } from '@tauri-apps/api/core'
import {
  commands,
  type ArticleVideoPlaybackDto,
  type ImportProgress as Progress,
  type RepairProgressDto as RepairProgress,
} from './generated/commands'
import { unwrapResponse } from './response'

export type {
  ImportReport as Report,
  MetricHistory,
  ShortPostContent,
  ShortPostMediaKind,
} from './generated/commands'
export type { ArticleVideoPlaybackDto, Progress, RepairProgress }
export type Row = Awaited<ReturnType<typeof listArticles>>[number]
export type ShortPost = Awaited<ReturnType<typeof listShortPosts>>[number]
export type Article = Awaited<ReturnType<typeof getArticle>>
export type ArticleVersion = Awaited<ReturnType<typeof articleVersions>>[number]
export type ResyncResult = Awaited<ReturnType<typeof resyncArticle>>
export type SearchHit = Awaited<ReturnType<typeof searchArticles>>[number]

export function importArchive(onProgress: (p: Progress) => void) {
  const progress = new Channel<Progress>()
  progress.onmessage = onProgress
  return unwrapResponse(commands.importArchive(progress), 'nullable')
}

export const metricHistory = (id: string) => unwrapResponse(commands.metricHistory(id))
export const syncMetrics = (id: string) => unwrapResponse(commands.syncMetrics(id))
export const listArticles = () => unwrapResponse(commands.listArticles())
export const listXReplies = (id: string) => unwrapResponse(commands.listXReplies(id))
export const listShortPosts = () => unwrapResponse(commands.listShortPosts())
export async function setShortPostFavorite(id: string, enabled: boolean) {
  await unwrapResponse(commands.setShortPostFavorite(id, enabled), 'empty')
}
export const searchArticles = (query: string) => unwrapResponse(commands.searchArticles(query))
export async function setFavorite(id: string, enabled: boolean) {
  await unwrapResponse(commands.setFavorite(id, enabled), 'empty')
}
export async function openSource(id: string) {
  await unwrapResponse(commands.openSource(id), 'empty')
}
export function repairMedia(id: string, update: (value: RepairProgress) => void) {
  const progress = new Channel<RepairProgress>()
  progress.onmessage = update
  return unwrapResponse(commands.repairMedia(id, progress))
}
export const getArticle = (id: string) => unwrapResponse(commands.getArticle(id))
export const articleVersions = (id: string) => unwrapResponse(commands.articleVersions(id))
export const getArticleVersion = (id: string, versionId: number) =>
  unwrapResponse(commands.getArticleVersion(id, versionId))
export const resyncArticle = (id: string) => unwrapResponse(commands.resyncArticle(id))

function imageBytes(bytes: unknown): ArrayBuffer {
  if (!(bytes instanceof ArrayBuffer)) throw new TypeError('图片响应不是 ArrayBuffer')
  return bytes
}
export async function getCover(id: string): Promise<ArrayBuffer> {
  return imageBytes(await commands.getCover(id))
}
export async function getMedia(id: string, position: number): Promise<ArrayBuffer> {
  return imageBytes(await commands.getMedia(id, position))
}
export async function getVersionCover(id: string, versionId: number): Promise<ArrayBuffer> {
  return imageBytes(await commands.getVersionCover(id, versionId))
}
export async function getVersionMedia(
  id: string,
  versionId: number,
  position: number,
): Promise<ArrayBuffer> {
  return imageBytes(await commands.getVersionMedia(id, versionId, position))
}

function videoBytes(bytes: unknown): ArrayBuffer {
  if (!(bytes instanceof ArrayBuffer)) throw new TypeError('视频响应不是 ArrayBuffer')
  return bytes
}

function videoBlob(bytes: ArrayBuffer) {
  if (!bytes.byteLength) throw new TypeError('视频响应为空')
  // Rust validates the container. Its EBML signature distinguishes WebM from MP4.
  const type = new Uint8Array(bytes, 0, 1)[0] === 0x1a ? 'video/webm' : 'video/mp4'
  return new Blob([bytes], { type })
}

export const startArticleVideo = (id: string, versionId: number | null, position: number) =>
  unwrapResponse(commands.startArticleVideo(id, versionId, position))

export async function stopArticleVideo(playbackId: string) {
  await unwrapResponse(commands.stopArticleVideo(playbackId), 'empty')
}

export async function getShortPostMedia(
  id: string,
  depth: number,
  position: number,
  variant: 'preview' | 'image' | 'video',
) {
  const bytes = await commands.getShortPostMedia(id, depth, position, variant === 'preview')
  if (variant === 'video') return videoBlob(videoBytes(bytes))
  const image = imageBytes(bytes)
  if (!image.byteLength) throw new TypeError('图片响应为空')
  return new Blob([image])
}

export async function getArticleVideoPoster(
  id: string,
  versionId: number | null,
  position: number,
) {
  return videoBytes(await commands.getArticleVideoPoster(id, versionId, position))
}

export async function openArticleVideo(id: string, versionId: number | null, position: number) {
  await unwrapResponse(commands.openArticleVideo(id, versionId, position), 'empty')
}
