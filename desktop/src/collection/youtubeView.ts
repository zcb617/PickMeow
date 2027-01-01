import type { YoutubeAttempt, YoutubeTask } from '../api/youtube'
import type { SchedulePlan } from '../api/browser'

const restrictionLabels = {
  http429: 'YouTube 请求过于频繁（HTTP 429）',
  rateLimit: 'YouTube 请求频率受限',
  humanVerification: 'YouTube 要求人机验证',
  loginRequired: 'YouTube 要求登录',
  unknown: 'YouTube 访问受限，具体原因未知',
}

export function youtubeRestrictionMessage(
  target: YoutubeAttempt['target'] | undefined,
  reason: YoutubeAttempt['restrictions'][number]['reason'],
) {
  const message = restrictionLabels[reason]
  if (!target) return message
  const stage = { channel: '频道采集', metrics: '互动更新', transcript: '逐字稿采集' }[target.stage]
  const id = target.videoId && target.videoId !== target.name ? `（${target.videoId}）` : ''
  return `${stage} · ${target.name}${id}：${message}`
}

export const youtubeTaskStatus = {
  running: '采集中',
  success: '全部成功',
  partial: '部分失败',
  failed: '全部失败',
  interrupted: '已中断',
  skipped: '有跳过',
} satisfies Record<YoutubeTask['status'], string>

export const youtubeTaskName = {
  channels: '采集视频',
  link: '采集视频',
  metrics: '同步互动',
} satisfies Record<YoutubeTask['kind'], string>

export function youtubeTaskState(task: Pick<YoutubeTask, 'status' | 'stopped'>) {
  return task.stopped ? 'stopped' : task.status
}

export function youtubeTaskStatusLabel(task: Pick<YoutubeTask, 'status' | 'stopped'>) {
  const state = youtubeTaskState(task)
  return state === 'stopped' ? '已终止' : youtubeTaskStatus[state]
}

export function youtubeChannelAttempts(attempts: YoutubeAttempt[]) {
  const latest = new Map<number, YoutubeAttempt>()
  for (const attempt of attempts) {
    const { stage, accountId } = attempt.target
    if (stage === 'channel' && accountId !== null) latest.set(accountId, attempt)
  }
  return [...latest.values()]
}

export function youtubeLatestAttempts(attempts: YoutubeAttempt[]) {
  const latest = new Map<string, YoutubeAttempt>()
  for (const attempt of attempts) {
    const { stage, accountId, videoId, window } = attempt.target
    const range = window ? `${window.fromDate}..${window.toDate}` : ''
    const key =
      stage === 'channel' && accountId !== null
        ? `channel:${accountId}:${range}`
        : `${stage}:${videoId ?? attempt.sequence}:${range}`
    latest.set(key, attempt)
  }
  return [...latest.values()]
}

export function youtubeTaskFailureMessages(
  task: Pick<YoutubeTask, 'error'>,
  attempts: YoutubeAttempt[],
) {
  const latest = youtubeLatestAttempts(attempts)
  const messages = new Set<string>()
  if (task.error && !latest.some(({ result }) => result.reason === task.error)) {
    messages.add(task.error)
  }
  for (const { target, result } of latest) {
    if (result.reason) messages.add(`${target.name} · ${result.reason}`)
    for (const { videoId, reason } of result.failures) {
      messages.add(`${target.name} · ${videoId} · ${reason}`)
    }
  }
  return [...messages]
}

export function youtubeAttemptFinished(attempt: YoutubeAttempt) {
  return ['success', 'partial', 'failed', 'skipped'].includes(attempt.result.status)
}

export function youtubeRunTitle(task: YoutubeTask, attempts: YoutubeAttempt[]) {
  if (task.trigger === 'retry' && task.sourceTaskId !== null) return `补采 #${task.sourceTaskId}`
  if (task.kind === 'link') return '粘贴链接'
  if (task.kind === 'metrics') return youtubeTaskName.metrics
  const total = youtubeChannelAttempts(attempts).length
  return total ? `${total} 个频道` : youtubeTaskName.channels
}

export function youtubeCollectionDate(date: string) {
  return date.replaceAll('-', '/')
}

export function youtubeScheduleSummary(plan: SchedulePlan['youtube'] | undefined) {
  if (!plan) return '定时计划不可用'
  return plan.enabled ? `每日 ${plan.times.join('、')}` : '定时采集已关闭'
}

export function youtubeTaskResult(task: YoutubeTask) {
  if (task.kind === 'metrics') return '互动更新见详情'
  const result = `归档 ${task.added} 条逐字稿`
  return task.unresolved ? `${result} · ${task.unresolved} 项待补采` : result
}

const youtubeHosts = ['youtube.com', 'www.youtube.com', 'm.youtube.com']

// This labels the view only. The service alone accepts or rejects the raw link and its video type.
export function linkDisplayPlatform(url: string) {
  try {
    const host = new URL(url).hostname
    if (youtubeHosts.includes(host) || host === 'youtu.be') return 'youtube'
    if (['x.com', 'www.x.com', 'twitter.com', 'www.twitter.com'].includes(host)) return 'x'
  } catch {
    // Invalid links still go through the same service validation.
  }
}

// Only show the immediate hint for explicit paths on unambiguous YouTube URLs.
export function isExplicitUnsupportedYoutubeLink(url: string) {
  const authority = /^https?:\/\/([^/?#]+)/i.exec(url)?.[1]
  if (!authority || authority.includes('@') || /[\\\x00-\x1f\x7f]/.test(url)) return false
  try {
    const { hostname, pathname, port } = new URL(url)
    return (
      !port && youtubeHosts.includes(hostname) && /^\/(shorts|live|playlist)(\/|$)/.test(pathname)
    )
  } catch {
    return false
  }
}
