import type { BilibiliAttempt, BilibiliPlan, BilibiliTask } from '../api/bilibili'

export const bilibiliTriggerName = { manual: '手动', scheduled: '定时', retry: '补采' } as const
export const bilibiliTaskName = {
  channels: '按 UP 主采集',
  link: '单链接采集',
  part: '单集采集',
  metrics: '同步互动',
} satisfies Record<BilibiliTask['kind'], string>
export const bilibiliTaskStatus = {
  running: '采集中',
  success: '成功',
  partial: '部分失败',
  failed: '失败',
  interrupted: '已中断',
  skipped: '已跳过',
} satisfies Record<BilibiliTask['status'], string>
export function bilibiliStatus(task: Pick<BilibiliTask, 'status' | 'stopped'>) {
  return task.stopped ? '已终止' : bilibiliTaskStatus[task.status]
}
export function bilibiliScheduleSummary(plan: BilibiliPlan | undefined) {
  if (!plan) return '定时计划不可用'
  if (!plan.enabled) return '定时采集已关闭'
  return plan.times.length ? `每日 ${plan.times.join('、')}` : '已开启但未设时间'
}
export function bilibiliTaskResult(task: BilibiliTask) {
  if (task.kind === 'metrics') return task.status === 'success' ? '互动更新成功' : '互动更新见详情'
  return `新增单视频 ${task.added} 条 · 多 P 占位 ${task.placeholdersAdded} 条${task.unresolved ? ` · 失败 ${task.unresolved} ${task.kind === 'channels' ? '个 UP 主' : '项'}` : ''}`
}
export function bilibiliRestriction(
  reason: BilibiliAttempt['restrictions'][number]['reason'] | null | undefined,
) {
  const labels = {
    http412: '触发 B 站访问限制（HTTP 412 / 访问频繁）',
    http429: 'B 站请求过于频繁（HTTP 429）',
    rateLimit: 'B 站访问频繁或请求被平台拦截',
    humanVerification: 'B 站要求人机验证',
    loginRequired: 'B 站需要登录或登录已失效',
    unknown: 'B 站访问受限，具体原因未知',
  }
  return labels[reason ?? 'unknown']
}
export const bilibiliCookiesHint =
  '请在「采集配置 → B 站采集」检查或设置有效的 B 站 Cookies 文件后补采。'
export function bilibiliAttemptStatus(attempt: BilibiliAttempt) {
  return {
    pending: '待执行',
    running: '采集中',
    success: '成功',
    partial: '部分失败',
    failed: '失败',
    interrupted: '已中断',
    skipped: '已跳过',
  }[attempt.result.status]
}
export function bilibiliChannelAttempts(attempts: BilibiliAttempt[]) {
  const latest = new Map<string, BilibiliAttempt>()
  for (const attempt of attempts) {
    if (attempt.target.stage === 'channel')
      latest.set(String(attempt.target.accountId ?? attempt.target.channelId), attempt)
  }
  return [...latest.values()]
}
export function isBilibiliLink(raw: string) {
  try {
    return [
      'bilibili.com',
      'www.bilibili.com',
      'm.bilibili.com',
      'space.bilibili.com',
      'b23.tv',
    ].includes(new URL(raw).hostname)
  } catch {
    return false
  }
}
