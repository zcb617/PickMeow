import type { Attempt, LiveAttempt, BatchRecord, Operation, PostTask } from '../api/batch'

export const taskName = {
  collect: '采集长文',
  post: '采集短文',
  metrics: '同步互动',
  media: '补采媒体',
}
export function taskType(op: Operation): keyof typeof taskName {
  return op.kind === 'article' || op.kind === 'author' ? 'collect' : op.kind
}
export const operationStatus = {
  success: '全部成功',
  failed: '全部失败',
  partial: '部分失败',
  skipped: '有跳过',
} satisfies Record<Operation['outcome'], string>
const operationOutcomeName = {
  success: '成功',
  failed: '失败',
  partial: '部分失败',
  skipped: '跳过',
} satisfies Record<Operation['outcome'], string>
export function operationResult(op: Operation) {
  const text = operationOutcomeName[op.outcome]
  if (op.kind === 'metrics') return `${text} 1 篇`
  return [text, op.summary].filter(Boolean).join(' · ')
}
export const batchStatusName = {
  running: '采集中',
  interrupted: '已中断',
  stopped: '已终止',
  success: '全部成功',
  partial: '部分失败',
  failed: '全部失败',
  skipped: '有跳过',
} satisfies Record<BatchRecord['discoveryStatus'] | BatchRecord['overallStatus'], string>
export function batchStatus(r: BatchRecord) {
  return batchStatusName[r.overallStatus]
}
export function missingMedia(articles: number, items: number | null) {
  return items == null
    ? `${articles} 篇文章缺媒体（项数待核实）`
    : `${articles} 篇文章缺失 ${items} 项媒体`
}
export function postResult(task: PostTask) {
  return [
    task.postId ? '单篇链接' : '作者成功 ' + task.success + '/' + task.total + ' 位',
    '入库 ' + task.added + ' 条',
    task.failed ? '失败 ' + task.failed + ' 位' : '',
  ]
    .filter(Boolean)
    .join('，')
}
export function batchResult(r: BatchRecord) {
  const { success, failed } = r.authorCounts
  const parts = [`作者成功 ${success}/${r.handles.length} 位`, `入库 ${r.added} 篇`]
  if (failed)
    parts.push(
      `失败 ${failed} 位${r.unresolved.length ? `（${r.unresolved.length} 位待处理）` : '（已解决）'}`,
    )
  const review = r.review
  if (review) {
    parts.push(review.planned ? `互动更新 ${review.success}/${review.planned} 篇` : '互动无需更新')
    if (review.failures.length) parts.push(`互动失败 ${review.failures.length} 篇`)
  }
  if (r.media.unverified) parts.push('旧任务媒体待核实')
  if (r.media.remaining) parts.push(missingMedia(r.media.articles, r.media.remaining))
  return parts.join('，')
}

export const triggerName = { manual: '手动', retry: '重试', scheduled: '定时' }
const outcomeName = {
  complete: '成功',
  failed: '失败',
  retry: '待重试',
  interrupted: '中断',
  skipped: '跳过',
}
export function attemptResult(log: Attempt | LiveAttempt) {
  if (log.outcome === 'retry' || log.outcome === 'failed') {
    const result = log.report?.added ? '部分成功' : '失败'
    return `${result} · ${log.outcome === 'retry' ? '待重试' : '待处理'}`
  }
  return `${log.retry ? '自动重试 · ' : ''}${outcomeName[log.outcome]}`
}

// Only the latest attempt for each author counts; retries revisit the same locked posts.
export function paywallTotal(logs: Attempt[]) {
  const latest = new Map<string, Attempt>()
  for (const log of logs) {
    const previous = latest.get(log.handle)
    if (!previous || previous.sequence < log.sequence) latest.set(log.handle, log)
  }
  return Array.from(latest.values()).reduce((n, log) => n + (log.report?.skipped ?? 0), 0)
}

const minute = new Intl.DateTimeFormat('zh-CN', {
  year: 'numeric',
  month: 'numeric',
  day: 'numeric',
  hour: '2-digit',
  minute: '2-digit',
  hour12: false,
})
export function collectionRange(report: NonNullable<Attempt['report']>) {
  return `${minute.format(report.from)} ～ ${minute.format(report.to)}`
}
export const date = (ms: number) => new Date(ms).toLocaleString('zh-CN', { hour12: false })
export const browserName = (key: string) => (key === 'docker' ? 'Docker 浏览器' : '日常浏览器')
export function counts(record: BatchRecord) {
  return record.authorCounts
}
export function status(record: BatchRecord) {
  return batchStatusName[record.discoveryStatus]
}
export function duration(record: Pick<BatchRecord, 'started' | 'ended'>) {
  if (!record.ended) return '—'
  const secs = Math.max(0, Math.floor((record.ended - record.started) / 1000))
  return `${Math.floor(secs / 60)} 分 ${secs % 60} 秒`
}
