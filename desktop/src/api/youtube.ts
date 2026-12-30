import { commands, type CollectResult_Serialize, type Plan_Serialize } from './generated/commands'
import type { CollectRequest } from './collection'
import { unwrapResponse } from './response'

export type YoutubePlan = Plan_Serialize['youtube']
export type YoutubeCollectRequest = Extract<
  CollectRequest,
  { mode: 'youtubeChannels' | 'youtubeRetry' }
>
export type YoutubeCollectResult = Extract<CollectResult_Serialize, { mode: 'youtube' }>
export type YoutubeVideoQuery = Parameters<typeof commands.listYoutubeVideos>[0]
export type YoutubeSort = NonNullable<YoutubeVideoQuery['sort']>
export type YoutubeVideo = Awaited<ReturnType<typeof listYoutubeVideos>>[number]
export type YoutubeVideoDetail = Awaited<ReturnType<typeof getYoutubeVideo>>
export type YoutubeMetricHistory = Awaited<ReturnType<typeof youtubeMetricHistory>>
export type YoutubeTask = Awaited<ReturnType<typeof youtubeHistory>>[number]
export type YoutubeTaskDetails = Awaited<ReturnType<typeof youtubeDetails>>
export type YoutubeAttempt = YoutubeTaskDetails['attempts'][number]

export const youtubeHistory = () => unwrapResponse(commands.youtubeHistory())
export const youtubeDetails = (taskId: number) => unwrapResponse(commands.youtubeDetails(taskId))
export type YoutubeAction = Parameters<typeof commands.controlYoutube>[1]
export async function controlYoutube(taskId: number, action: YoutubeAction) {
  await unwrapResponse(commands.controlYoutube(taskId, action), 'empty')
}
export const listYoutubeVideos = (query: YoutubeVideoQuery = {}) =>
  unwrapResponse(commands.listYoutubeVideos(query))
export const youtubeChannelId = (accountId: number) =>
  unwrapResponse(commands.youtubeChannelId(accountId), 'nullable')
export const getYoutubeVideo = (id: string) => unwrapResponse(commands.getYoutubeVideo(id))
export async function getYoutubeCover(id: string): Promise<ArrayBuffer> {
  const bytes = await commands.getYoutubeCover(id)
  if (!(bytes instanceof ArrayBuffer)) throw new TypeError('封面响应不是 ArrayBuffer')
  return bytes
}
export async function setYoutubeFavorite(id: string, enabled: boolean) {
  await unwrapResponse(commands.setYoutubeFavorite(id, enabled), 'empty')
}
export const youtubeFavoriteCount = () => unwrapResponse(commands.youtubeFavoriteCount())
export async function openYoutubeChannel(id: string) {
  await unwrapResponse(commands.openYoutubeChannel(id), 'empty')
}

export async function openYoutubeSource(id: string) {
  await unwrapResponse(commands.openYoutubeSource(id), 'empty')
}
export const youtubeMetricHistory = (id: string) =>
  unwrapResponse(commands.youtubeMetricHistory(id))
export const syncYoutubeMetrics = (id: string) => unwrapResponse(commands.syncYoutubeMetrics(id))
