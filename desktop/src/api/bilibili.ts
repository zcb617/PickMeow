import { commands, type CollectResult_Serialize, type Plan_Serialize } from './generated/commands'
import type { CollectRequest } from './collection'
import { unwrapResponse } from './response'

export type BilibiliPlan = Plan_Serialize['bilibili']
export type BilibiliCollectRequest = Extract<
  CollectRequest,
  { mode: 'bilibiliChannels' | 'bilibiliRetry' | 'bilibiliPart' }
>
export type BilibiliCollectResult = Extract<CollectResult_Serialize, { mode: 'bilibili' }>
export type BilibiliVideoQuery = Parameters<typeof commands.listBilibiliVideos>[0]
export type BilibiliSort = NonNullable<BilibiliVideoQuery['sort']>
export type BilibiliVideo = Awaited<ReturnType<typeof listBilibiliVideos>>[number]
export type BilibiliVideoDetail = Awaited<ReturnType<typeof getBilibiliVideo>>
export type BilibiliPart = BilibiliVideoDetail['parts'][number]
export type BilibiliChannel = Awaited<ReturnType<typeof bilibiliChannels>>[number]
export type BilibiliMetricHistory = Awaited<ReturnType<typeof bilibiliMetricHistory>>
export type BilibiliTask = Awaited<ReturnType<typeof bilibiliHistory>>[number]
export type BilibiliTaskDetails = Awaited<ReturnType<typeof bilibiliDetails>>
export type BilibiliAttempt = BilibiliTaskDetails['attempts'][number]
export type BilibiliRunState = NonNullable<Awaited<ReturnType<typeof bilibiliRunState>>>
export type BilibiliAction = Parameters<typeof commands.controlBilibiliRun>[1]

export const bilibiliHistory = () => unwrapResponse(commands.bilibiliHistory())
export const bilibiliDetails = (taskId: number) => unwrapResponse(commands.bilibiliDetails(taskId))
export const bilibiliRunState = (taskId?: number | null) =>
  unwrapResponse(commands.bilibiliRunState(taskId ?? null), 'nullable')
export async function controlBilibiliRun(taskId: number, action: BilibiliAction) {
  await unwrapResponse(commands.controlBilibiliRun(taskId, action), 'empty')
}
export const listBilibiliVideos = (query: BilibiliVideoQuery = {}) =>
  unwrapResponse(commands.listBilibiliVideos(query))
export const bilibiliChannels = () => unwrapResponse(commands.bilibiliChannels())
export const bilibiliChannelId = (accountId: number) =>
  unwrapResponse(commands.bilibiliChannelId(accountId), 'nullable')
export const getBilibiliVideo = (bvid: string) => unwrapResponse(commands.getBilibiliVideo(bvid))
export async function getBilibiliCover(bvid: string): Promise<ArrayBuffer> {
  const bytes = await commands.getBilibiliCover(bvid)
  if (!(bytes instanceof ArrayBuffer)) throw new TypeError('封面响应不是 ArrayBuffer')
  return bytes
}
export async function setBilibiliFavorite(bvid: string, enabled: boolean) {
  await unwrapResponse(commands.setBilibiliFavorite(bvid, enabled), 'empty')
}
export const bilibiliFavoriteCount = () => unwrapResponse(commands.bilibiliFavoriteCount())
export async function openBilibiliSource(bvid: string, part?: number | null) {
  await unwrapResponse(commands.openBilibiliSource(bvid, part ?? null), 'empty')
}
export async function openBilibiliChannel(channelId: string) {
  await unwrapResponse(commands.openBilibiliChannel(channelId), 'empty')
}
export const bilibiliMetricHistory = (bvid: string) =>
  unwrapResponse(commands.bilibiliMetricHistory(bvid))
export const syncBilibiliMetrics = (bvid: string) =>
  unwrapResponse(commands.syncBilibiliMetrics(bvid))
