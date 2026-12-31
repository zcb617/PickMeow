<script setup lang="ts">
import { computed } from 'vue';
import type {
  YoutubeAction,
  YoutubeAttempt,
  YoutubeTask,
  YoutubeTaskDetails,
} from '../api/youtube';
import { date, triggerName } from './batchView';
import {
  youtubeAttemptFinished,
  youtubeChannelAttempts,
  youtubeRestrictionMessage,
  youtubeRunTitle,
} from './youtubeView';

const props = defineProps<{
  task?: YoutubeTask;
  details?: YoutubeTaskDetails;
  submitted?: { title: string; url?: string; started: number };
  action?: YoutubeAction;
  connected: boolean;
}>();
const emit = defineEmits<{ collect: []; control: [action: YoutubeAction] }>();

const attempts = computed(() => props.details?.attempts ?? []);
const channels = computed(() => youtubeChannelAttempts(attempts.value));
const channelsDone = computed(() => channels.value.filter(youtubeAttemptFinished).length);
const active = computed(() => attempts.value.find(item => item.result.status === 'running'));
const metrics = computed(() => attempts.value.filter(item => item.target.stage === 'metrics'));
const metricsDone = computed(() => metrics.value.filter(youtubeAttemptFinished).length);
const metricsPhase = computed(
  () =>
    props.task?.kind === 'metrics' ||
    (metrics.value.length > 0 && !active.value) ||
    active.value?.target.stage === 'metrics',
);
const phase = computed(() => props.details?.run?.phase);
const videos = computed(() => props.details?.run?.videos);
const metricsTotal = computed(() => {
  if (props.task?.kind === 'metrics') return 1;
  return videos.value?.phase === 'process' ? videos.value.total : undefined;
});
const percent = computed(() => {
  const total = metricsPhase.value ? metricsTotal.value : channels.value.length;
  const done = metricsPhase.value ? metricsDone.value : channelsDone.value;
  return total ? Math.round((done / total) * 100) : undefined;
});
const paused = computed(() => phase.value === 'paused');
const cooling = computed(() => phase.value === 'cooldown');
const restriction = computed(() =>
  youtubeRestrictionMessage(active.value?.target, props.details?.run?.restriction ?? 'unknown'),
);
const stopping = computed(() => phase.value === 'stopping' || props.action === 'stop');
const pausing = computed(
  () => phase.value === 'pausing' || (phase.value !== 'paused' && props.action === 'pause'),
);
const isLink = computed(() => (props.task ? props.task.kind === 'link' : !!props.submitted?.url));
const logs = computed(() => [...attempts.value].filter(youtubeAttemptFinished).reverse());
const started = computed(() => props.task?.startedMs ?? props.submitted?.started);
const attemptLabel: Partial<Record<YoutubeAttempt['result']['status'], string>> = {
  skipped: '已跳过',
  success: '成功',
  partial: '部分失败',
  failed: '失败',
};
</script>

<template>
  <div class="status-card">
    <div class="status-top">
      <span class="pill" :class="paused ? 'paused' : 'running'">{{
        paused ? '已暂停' : cooling ? '等待重试' : '采集中'
      }}</span>
      <strong v-if="task"
        >{{ triggerName[task.trigger] }} · {{ youtubeRunTitle(task, attempts) }}</strong
      >
      <strong v-else-if="submitted">{{ submitted.title }}</strong>
      <span v-if="started !== undefined" class="status-meta">{{ date(started) }}</span>
      <div v-if="task?.kind === 'channels'" class="status-actions row">
        <button type="button" class="primary" :disabled="!connected" @click="emit('collect')">
          ＋ 发起采集
        </button>
        <button
          type="button"
          :disabled="!connected || !phase || pausing || stopping || !!action"
          @click="emit('control', paused ? 'continue' : 'pause')"
        >
          {{ paused ? '继续采集' : '暂停采集' }}
        </button>
        <button
          type="button"
          class="danger-ghost"
          :disabled="!connected || !phase || stopping || !!action"
          @click="emit('control', 'stop')"
        >
          终止采集
        </button>
      </div>
    </div>
    <div class="track" role="progressbar" aria-label="采集进度" :aria-valuenow="percent">
      <div
        :class="{ indeterminate: percent === undefined }"
        :style="percent === undefined ? undefined : { width: percent + '%' }"
      />
    </div>
    <div class="row" role="status">
      <small v-if="stopping || pausing">
        正在{{ stopping ? '终止' : '暂停' }}，已开始的单项会先处理完。
      </small>
      <small v-else-if="cooling || (paused && details?.run?.restricted)">
        {{ restriction }}。{{
          cooling
            ? '稍后将自动重试。'
            : '自动重试次数已用完，已入库的视频保留。请稍后点击「继续采集」。'
        }}
      </small>
      <small v-else-if="paused">已暂停，点击「继续采集」将从当前位置继续。</small>
      <small v-else-if="isLink"
        >{{ submitted?.url ?? active?.target.videoId ?? ''
        }}<template v-if="submitted?.url || active?.target.videoId"> · </template
        >正在采集视频逐字稿…</small
      >
      <small v-else-if="metricsPhase"
        >正在同步互动<template v-if="active"> · {{ active.target.name }}</template></small
      >
      <small v-else-if="active">
        {{ active.target.automaticRetry ? '自动重试' : '正在采集' }}
        <strong>{{ active.target.name }}</strong><template v-if="videos?.phase === 'scan'">
          · 检查频道，已发现 {{ videos.found }} 个视频</template
        ><template v-else-if="videos?.phase === 'process'">
          · 已处理 {{ videos.done }} / {{ videos.total }} 个视频</template
        >
      </small>
      <small v-else>正在准备采集…</small>
      <small v-if="channels.length" class="push">
        已处理 <strong>{{ channelsDone }} / {{ channels.length }}</strong> 个频道 · 本轮入库
        <strong>{{ task?.added }}</strong> 条逐字稿
      </small>
    </div>
  </div>
  <div v-if="metrics.length || logs.length" class="detail-log">
    <div v-if="metrics.length" class="row">
      <strong>互动更新</strong> 已处理 {{ metricsDone
      }}<template v-if="metricsTotal"> / {{ metricsTotal }} 个视频</template> · 成功
      {{ metrics.filter(item => item.result.status === 'success').length }} · 失败
      {{ metrics.filter(item => item.result.status === 'failed').length }}
    </div>
    <div
      v-for="item in logs"
      :key="item.sequence"
      :class="{ warn: item.result.status !== 'success' }"
    >
      {{ item.target.name }} · {{ attemptLabel[item.result.status]
      }}<template v-if="item.result.reason"> · {{ item.result.reason }}</template>
    </div>
  </div>
</template>

<style scoped>
.track .indeterminate {
  background: linear-gradient(90deg, #dde6f0 30%, #3971a9 50%, #dde6f0 70%) 0 0 / 200% 100%;
}
@media (prefers-reduced-motion: no-preference) {
  .track .indeterminate {
    animation: youtube-progress 1.5s linear infinite;
  }
}
@keyframes youtube-progress {
  to {
    background-position: -200% 0;
  }
}
</style>
