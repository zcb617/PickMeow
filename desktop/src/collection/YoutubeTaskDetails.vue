<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue';
import { youtubeDetails, type YoutubeTask, type YoutubeTaskDetails } from '../api/youtube';
import { triggerName } from './batchView';
import { youtubeTaskHistoryTime } from './youtubeTaskHistoryView';
import {
  youtubeCollectionDate,
  youtubeRestrictionMessage,
  youtubeTaskName,
  youtubeTaskResult,
  youtubeTaskStatusLabel,
} from './youtubeView';

const props = defineProps<{ task: YoutubeTask; busy: boolean }>();
const emit = defineEmits<{ close: []; retry: [task: YoutubeTask]; video: [id: string] }>();
const details = ref<YoutubeTaskDetails>();
const error = ref('');
const loading = ref(false);
const closeButton = ref<HTMLButtonElement>();
const attempts = computed(() => details.value?.attempts ?? []);
const restrictions = computed(() =>
  attempts.value.flatMap(({ target, restrictions }) =>
    restrictions.map(event => ({
      ...event,
      message: youtubeRestrictionMessage(target, event.reason),
    })),
  ),
);
const resolved = computed(() => props.task.resolved);
const retryLabel = computed(() =>
  props.task.kind === 'channels'
    ? `重试本轮待处理频道（${props.task.unresolved}）`
    : `补采失败项（${props.task.unresolved}）`,
);
const summary = computed(() => {
  const { task } = props;
  const updated = attempts.value.filter(
    ({ target, result }) => target.stage === 'metrics' && result.status === 'success',
  ).length;
  const metrics = updated ? `已更新 ${updated} 条互动记录。` : '';
  if (task.kind === 'metrics') return metrics;
  if (task.kind === 'link' && task.status === 'success' && task.added === 0) {
    return '已归档，未重复转写。';
  }
  return metrics ? `${youtubeTaskResult(task)}，${metrics}` : youtubeTaskResult(task);
});
const targets = computed(() => {
  const groups = new Map<string, Map<number | string, string>>();
  for (const { target } of attempts.value) {
    if (props.task.kind === 'channels' && target.stage !== 'channel') continue;
    const { accountId, videoId, name, window } = target;
    const range = window
      ? `${youtubeCollectionDate(window.fromDate)} 至 ${youtubeCollectionDate(window.toDate)}`
      : '';
    const names = groups.get(range) ?? new Map<number | string, string>();
    names.set(accountId ?? videoId ?? name, name);
    groups.set(range, names);
  }
  return Array.from(groups, ([range, names]) => ({ range, names: [...names.values()].join('、') }));
});
const failureMessages = computed(() => {
  const messages = new Set<string>();
  const { error } = props.task;
  if (error && !attempts.value.some(({ result }) => result.reason === error)) messages.add(error);
  for (const { target, result } of attempts.value) {
    if (result.reason) messages.add(`${target.name} · ${result.reason}`);
    for (const { videoId, reason } of result.failures) {
      messages.add(`${target.name} · ${videoId} · ${reason}`);
    }
  }
  return [...messages];
});
const automaticRetryFailed = computed(() =>
  attempts.value.some(
    ({ target, result, resolved }) =>
      target.automaticRetry && !resolved && ['partial', 'failed'].includes(result.status),
  ),
);
const archivedVideoId = computed(() => {
  const { kind, trigger } = props.task;
  if (kind === 'channels' || (kind === 'metrics' && trigger !== 'manual')) return;
  const videos = new Set<string>();
  for (const { target, result } of attempts.value) {
    if (!target.videoId) continue;
    if (
      kind === 'metrics'
        ? target.stage === 'metrics'
        : target.stage === 'transcript' && result.status === 'success'
    ) {
      videos.add(target.videoId);
    }
  }
  if (videos.size === 1) return videos.values().next().value;
});

onMounted(() => closeButton.value?.focus());

watch(
  () => props.task,
  async (task, previous, cleanup) => {
    let stale = false;
    cleanup(() => {
      stale = true;
    });
    if (previous?.id !== task.id) details.value = undefined;
    error.value = '';
    loading.value = true;
    try {
      const result = await youtubeDetails(task.id);
      if (!stale) details.value = result;
    } catch (e) {
      if (!stale) error.value = `无法读取任务详情：${e}`;
    } finally {
      if (!stale) loading.value = false;
    }
  },
  { immediate: true },
);
</script>

<template>
  <form @submit.prevent>
    <header>
      <strong id="modal-title">任务详情 · {{ youtubeTaskName[task.kind] }} #{{ task.id }}</strong>
      <button
        ref="closeButton"
        type="button"
        class="push"
        data-action="close"
        autofocus
        @click="emit('close')"
      >
        关闭
      </button>
    </header>
    <div class="detail-log">
      <div class="row">
        <strong>
          {{ triggerName[task.trigger] }} ·
          {{ task.status === 'success' ? '成功' : youtubeTaskStatusLabel(task) }} </strong
        >{{ summary }}
      </div>
      <p>执行时间：{{ youtubeTaskHistoryTime(task.startedMs) }}</p>
      <p>
        <template v-for="({ range, names }, index) in targets" :key="range">
          <br v-if="index" />{{ names
          }}<template v-if="range"
            >{{ ' · ' }}<span data-history-window>{{ range }}</span></template
          >
        </template>
        <template v-if="task.sourceTaskId !== null">
          {{ targets.length ? ' · ' : '' }}补采自 #{{ task.sourceTaskId }}
        </template>
      </p>
      <div v-if="error" class="warn" role="alert">{{ error }}</div>
      <div v-if="loading && !details" role="status">正在读取频道和视频明细…</div>
      <div v-if="restrictions.length" class="note">
        <strong>访问受限记录</strong>
        <div v-for="(event, index) in restrictions" :key="index">
          {{ youtubeTaskHistoryTime(event.atMs) }} · {{ event.message }} ·
          {{ event.paused ? '自动重试次数已用完，任务已暂停' : '等待自动重试' }}
        </div>
      </div>
      <div v-if="failureMessages.length || resolved || automaticRetryFailed" class="note">
        <template v-for="(message, index) in failureMessages" :key="message">
          <br v-if="index" />{{ message }}
        </template>
        <template v-if="resolved || automaticRetryFailed">
          <br v-if="failureMessages.length" />{{
            resolved ? '已解决 · 原任务结果保留' : '自动重试一次后仍未完成。'
          }}
        </template>
      </div>
      <div class="row">
        <button
          v-if="task.unresolved && task.status !== 'running'"
          type="button"
          class="primary"
          :data-action="`retry:${task.id}`"
          :disabled="busy"
          @click="emit('retry', task)"
        >
          {{ retryLabel }}
        </button>
        <button
          v-else-if="archivedVideoId"
          type="button"
          class="primary"
          :data-action="`openVideo:${archivedVideoId}`"
          @click="emit('video', archivedVideoId)"
        >
          查看素材
        </button>
      </div>
    </div>
  </form>
</template>
