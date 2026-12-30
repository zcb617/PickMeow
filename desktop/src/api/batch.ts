import { Channel } from '@tauri-apps/api/core'
import {
  commands,
  type BatchMediaProgress,
  type Control as BatchAction,
} from './generated/commands'
import { unwrapResponse } from './response'

export type { BatchAction, BatchMediaProgress }
export type BatchHistory = Awaited<ReturnType<typeof batchHistory>>
export type BatchRecord = BatchHistory['records'][number]
export type Operation = BatchHistory['operations'][number]
export type Review = NonNullable<BatchRecord['review']>
export type MetricFailure = Review['failures'][number]
export type Attempt = Awaited<ReturnType<typeof batchDetails>>[number]

type BatchProgressChannel = Parameters<typeof commands.watchBatch>[0]
export type BatchEvent = Parameters<BatchProgressChannel['onmessage']>[0]
export type BatchSummary = Extract<BatchEvent, { type: 'finished' }>['summary']
export type LiveAttempt = Extract<BatchEvent, { type: 'attempt' }>

export async function watchBatch(update: (event: BatchEvent) => void) {
  const progress = new Channel<BatchEvent>()
  progress.onmessage = update
  await unwrapResponse(commands.watchBatch(progress), 'empty')
}
export function repairBatchMedia(id: number, update: (value: BatchMediaProgress) => void) {
  const progress = new Channel<BatchMediaProgress>()
  progress.onmessage = update
  return unwrapResponse(commands.repairBatchMedia(id, progress))
}
export const shortPostHistory = (latestOnly: boolean) =>
  unwrapResponse(commands.shortPostHistory(latestOnly))
export const shortPostDetails = (id: Parameters<typeof commands.shortPostDetails>[0]) =>
  unwrapResponse(commands.shortPostDetails(id))
export type PostTask = Awaited<ReturnType<typeof shortPostHistory>>[number]
export type PostAuthorRecord = Awaited<ReturnType<typeof shortPostDetails>>[number]
export const batchHistory = () => unwrapResponse(commands.batchHistory())
export const batchDetails = (id: Parameters<typeof commands.batchDetails>[0]) =>
  unwrapResponse(commands.batchDetails(id))
export async function shortPostScreenshot(id: number, handle: string): Promise<ArrayBuffer> {
  if (!Number.isSafeInteger(id)) throw new RangeError('任务编号必须为安全整数')
  const bytes = await commands.shortPostScreenshot(id, handle)
  if (!(bytes instanceof ArrayBuffer)) throw new TypeError('截图响应不是 ArrayBuffer')
  return bytes
}
export async function batchScreenshot(
  id: number,
  sequence: number,
  index: number,
): Promise<ArrayBuffer> {
  if (
    !Number.isSafeInteger(id) ||
    !Number.isSafeInteger(sequence) ||
    !Number.isSafeInteger(index) ||
    sequence < 0 ||
    index < 0
  ) {
    throw new RangeError('截图参数必须为安全整数，序号和索引不能为负数')
  }
  const bytes = await commands.batchScreenshot(id, sequence, index)
  if (!(bytes instanceof ArrayBuffer)) throw new TypeError('截图响应不是 ArrayBuffer')
  return bytes
}
export async function collectBatch(retry: boolean, source?: number) {
  if (source !== undefined && !Number.isSafeInteger(source))
    throw new RangeError('来源任务编号必须为安全整数')
  await unwrapResponse(commands.collectBatch(retry, source ?? null), 'empty')
}
export async function controlBatch(action: BatchAction) {
  await unwrapResponse(commands.controlBatch(action), 'empty')
}
