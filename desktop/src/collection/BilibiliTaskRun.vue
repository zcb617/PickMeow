<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue';
import type { BilibiliAction, BilibiliTask, BilibiliTaskDetails } from '../api/bilibili';
import { formatVideoObservation as date } from '../library/videoView';
import { bilibiliTriggerName as triggerName } from './bilibiliView';
import {
  bilibiliChannelAttempts,
  bilibiliRestriction,
  bilibiliTaskName,
  bilibiliCookiesHint,
} from './bilibiliView';
const props = defineProps<{
  task?: BilibiliTask;
  details?: BilibiliTaskDetails;
  submitted?: { title: string; started: number; url?: string };
  action?: BilibiliAction;
  connected: boolean;
}>();
const emit = defineEmits<{ control: [action: BilibiliAction] }>();
const attempts = computed(() => props.details?.attempts ?? []);
const channels = computed(() => bilibiliChannelAttempts(attempts.value));
const finished = computed(
  () => channels.value.filter(item => !['pending', 'running'].includes(item.result.status)).length,
);
const active = computed(() => attempts.value.find(item => item.result.status === 'running'));
const run = computed(() => props.details?.run);
const percent = computed(() =>
  channels.value.length
    ? Math.round((finished.value / channels.value.length) * 100)
    : run.value?.videos?.phase === 'process' && run.value.videos.total
      ? Math.round((run.value.videos.done / run.value.videos.total) * 100)
      : undefined,
);
const paused = computed(() => run.value?.phase === 'paused');
const now = ref(Date.now());
let timer: ReturnType<typeof setInterval>;
onMounted(() => {
  timer = setInterval(() => {
    now.value = Date.now();
  }, 1000);
});
onUnmounted(() => clearInterval(timer));
const remaining = computed(() =>
  run.value?.cooldownUntilMs == null
    ? null
    : Math.max(0, Math.ceil((run.value.cooldownUntilMs - now.value) / 1000)),
);
</script>
<template>
  <div class="status-card">
    <div class="status-top">
      <span class="pill" :class="paused ? 'warn-pill' : 'muted-pill'">{{
        paused
          ? '已暂停'
          : run?.phase === 'cooldown'
            ? '等待重试'
            : run?.phase === 'stopping'
              ? '正在终止'
              : '采集中'
      }}</span>
      <strong>{{
        task ? `${triggerName[task.trigger]} · ${bilibiliTaskName[task.kind]}` : submitted?.title
      }}</strong>
      <span class="muted">{{ date(task?.startedMs ?? submitted?.started ?? 0) }}</span>
      <div v-if="task?.kind === 'channels'" class="buttons push">
        <button
          type="button"
          :disabled="
            !connected || !run || !!action || run.phase === 'pausing' || run.phase === 'stopping'
          "
          @click="emit('control', paused ? 'continue' : 'pause')"
        >
          {{ paused ? '继续采集' : '暂停采集' }}
        </button>
        <button
          type="button"
          class="danger"
          :disabled="!connected || !run || !!action || run.phase === 'stopping'"
          @click="emit('control', 'stop')"
        >
          终止采集
        </button>
      </div>
    </div>
    <div class="track" role="progressbar" aria-label="B 站采集进度" :aria-valuenow="percent">
      <div
        :class="{ indeterminate: percent === undefined }"
        :style="percent === undefined ? undefined : { width: percent + '%' }"
      />
    </div>
    <div class="row" role="status">
      <small v-if="run?.phase === 'cooldown'"
        >{{ bilibiliRestriction(run.restriction) }}。<template v-if="remaining !== null"
          >冷却剩余 {{ remaining }} 秒，</template
        >稍后将自动重试。</small
      >
      <small v-else-if="run?.phase === 'stopping' || action === 'stop'"
        >正在终止，已开始的单项会先处理完。</small
      >
      <small v-else-if="run?.phase === 'pausing' || action === 'pause'"
        >正在暂停，已开始的单项会先处理完。</small
      >
      <small v-else-if="paused">{{
        run?.restricted
          ? `${bilibiliRestriction(run.restriction)}。${bilibiliCookiesHint}`
          : '已暂停，点击「继续采集」将从当前位置继续。'
      }}</small>
      <small v-else-if="active"
        >{{
          active.target.automaticRetry
            ? '自动重试'
            : active.target.stage === 'metrics'
              ? '正在同步互动'
              : '正在采集'
        }}
        {{ active.target.name
        }}<template v-if="run?.videos?.phase === 'scan'">
          · 检查 UP 主投稿，已发现 {{ run.videos.found }} 个视频</template
        ><template v-else-if="run?.videos?.phase === 'process'">
          · 已处理 {{ run.videos.done }} / {{ run.videos.total }} 个视频</template
        ></small
      >
      <small v-else>正在准备采集…</small>
      <small v-if="channels.length" class="push"
        >已处理 {{ finished }} / {{ channels.length }} 个 UP 主 · 新增单视频
        {{ task?.added ?? 0 }} 条 · 多 P 占位 {{ task?.placeholdersAdded ?? 0 }} 条</small
      >
    </div>
  </div>
</template>
<style scoped>
.status-card {
  padding: 16px;
  margin: 16px;
  border: 1px solid var(--line);
  border-radius: 8px;
}
.status-top {
  display: flex;
  flex-wrap: wrap;
  gap: 9px;
  align-items: center;
}
.track {
  height: 6px;
  margin: 16px 0 10px;
  background: #e2eaf3;
  overflow: hidden;
  border-radius: 4px;
}
.track > div {
  height: 100%;
  background: var(--blue);
}
.track .indeterminate {
  width: 100%;
  background: linear-gradient(90deg, #dde6f0 30%, #3971a9 50%, #dde6f0 70%) 0 0 / 200% 100%;
}
@media (prefers-reduced-motion: no-preference) {
  .indeterminate {
    animation: bilibili-progress 1.5s linear infinite;
  }
}
@keyframes bilibili-progress {
  to {
    background-position: -200% 0;
  }
}
</style>
