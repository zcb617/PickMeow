<script setup lang="ts">
import { computed, ref } from 'vue';
import type { BatchRecord, Operation, PostTask } from '../api/batch';
import type { YoutubeTask } from '../api/youtube';
import { youtubeTaskName, youtubeTaskResult, youtubeTaskStatusLabel } from './youtubeView';
import { youtubeTaskHistoryTime } from './youtubeTaskHistoryView';
import {
  batchResult,
  batchStatus,
  batchStatusName,
  postResult,
  date,
  operationResult,
  operationStatus,
  taskName,
  taskType,
  triggerName,
} from './batchView';
import DatePicker from './DatePicker.vue';
import SelectBox from '../SelectBox.vue';
const props = withDefaults(
  defineProps<{
    records?: BatchRecord[];
    posts?: PostTask[];
    operations?: Operation[];
    youtube?: YoutubeTask[];
    visible?: boolean;
    disabled?: boolean;
    repairing?: number;
  }>(),
  { visible: true },
);
const emit = defineEmits<{
  details: [record: BatchRecord];
  post: [task: PostTask];
  youtube: [task: YoutubeTask];
  repair: [record: BatchRecord];
  operation: [op: Operation];
  refresh: [];
}>();
const kind = ref('');
const trigger = ref('');
const state = ref('');
const day = ref('');
const kindOptions = [
  { value: '', label: '全部任务类型' },
  ...Object.values(taskName).map(label => ({ value: label, label })),
];
const youtubeKinds = [...new Set(Object.values(youtubeTaskName))];
const triggerOptions = [
  { value: '', label: '全部触发方式' },
  ...Object.entries(triggerName).map(([value, label]) => ({ value, label })),
];
const stateOptions = [
  { value: '', label: '全部状态' },
  ...['全部成功', '部分失败', '全部失败', '有跳过', '已中断', '已终止'].map(s => ({
    value: s,
    label: s,
  })),
];
const rows = computed(() =>
  [
    ...(props.records ?? []).map(batch => ({
      batch,
      post: null,
      op: null,
      started: batch.started,
      kind: taskName.collect,
      trigger: batch.trigger,
      status: batchStatus(batch),
      result: batchResult(batch),
    })),
    ...(props.posts ?? []).map(post => ({
      batch: null,
      post,
      op: null,
      started: post.started,
      kind: taskName.post,
      trigger: post.trigger,
      status: batchStatusName[post.status],
      result: postResult(post),
    })),
    ...(props.operations ?? []).map(op => ({
      post: null,
      batch: null,
      op,
      started: op.started,
      kind: taskName[taskType(op)],
      trigger: 'manual' as const,
      status: operationStatus[op.outcome],
      result: operationResult(op),
    })),
  ].sort((a, b) => b.started - a.started),
);
function matches(rowKind: string, rowTrigger: string, rowStatus: string, started: number) {
  if (kind.value && kind.value !== rowKind) return false;
  if (trigger.value && trigger.value !== rowTrigger) return false;
  if (state.value && state.value !== rowStatus) return false;
  if (!day.value) return true;
  return +new Date(`${day.value}T00:00:00`) === new Date(started).setHours(0, 0, 0, 0);
}
const filtered = computed(() =>
  rows.value.filter(r => matches(r.kind, r.trigger, r.status, r.started)),
);
const filteredYoutube = computed(() =>
  (props.youtube ?? [])
    .filter(task =>
      matches(
        youtubeTaskName[task.kind],
        task.trigger,
        youtubeTaskStatusLabel(task),
        task.startedMs,
      ),
    )
    .sort((a, b) => b.startedMs - a.startedMs),
);
function inspect(row: (typeof rows.value)[number]) {
  if (row.batch) emit('details', row.batch);
  else if (row.post) emit('post', row.post);
  else if (row.op) emit('operation', row.op);
}
</script>

<template>
  <template v-if="youtube">
    <div v-show="visible" class="history-tools">
      <select v-model="kind" aria-label="任务类型" data-filter="type">
        <option value="">全部任务类型</option>
        <option v-for="label in youtubeKinds" :key="label" :value="label">{{ label }}</option>
      </select>
      <select v-model="trigger" aria-label="触发方式" data-filter="trigger">
        <option v-for="option in triggerOptions" :key="option.value" :value="option.value">
          {{ option.label }}
        </option>
      </select>
      <select v-model="state" aria-label="状态" data-filter="result">
        <option v-for="option in stateOptions" :key="option.value" :value="option.value">
          {{ option.label }}
        </option>
      </select>
      <input v-model="day" type="date" aria-label="执行日期" data-filter="date" />
      <button
        v-if="day || state || trigger || kind"
        type="button"
        data-action="clearJobs"
        @click="day = state = trigger = kind = ''"
      >
        清空筛选
      </button>
      <span class="push">共 {{ filteredYoutube.length }} 条</span>
      <button type="button" data-action="refreshJobs" @click="emit('refresh')">刷新</button>
    </div>
    <div v-show="visible" class="scroll">
      <table class="history" aria-label="采集历史">
        <thead>
          <tr>
            <th>执行时间</th>
            <th>任务类型</th>
            <th class="trigger">触发方式</th>
            <th>执行结果</th>
            <th>操作</th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="task in filteredYoutube"
            :key="task.id"
            :data-action="`job:${task.id}`"
            @click="emit('youtube', task)"
          >
            <td>{{ youtubeTaskHistoryTime(task.startedMs) }}</td>
            <td>{{ youtubeTaskName[task.kind] }}</td>
            <td class="trigger">{{ triggerName[task.trigger] }}</td>
            <td class="result">
              <span v-if="task.status !== 'success'" class="warn"
                >{{ youtubeTaskStatusLabel(task) }} · </span
              >{{ youtubeTaskResult(task)
              }}<template v-if="task.sourceTaskId !== null">{{
                ` · 补采自 #${task.sourceTaskId}`
              }}</template
              ><template v-if="task.resolved">（已解决）</template>
            </td>
            <td>
              <button
                type="button"
                :data-action="`job:${task.id}`"
                @click.stop="emit('youtube', task)"
              >
                查看详情
              </button>
            </td>
          </tr>
          <tr v-if="!filteredYoutube.length">
            <td colspan="5" class="empty">没有符合筛选条件的任务。</td>
          </tr>
        </tbody>
      </table>
    </div>
  </template>
  <div v-else class="history x-history">
    <div class="tools">
      <SelectBox v-model="kind" label="任务类型" :options="kindOptions" />
      <SelectBox v-model="trigger" label="触发方式" :options="triggerOptions" />
      <SelectBox v-model="state" label="执行状态" :options="stateOptions" />
      <DatePicker v-model="day" />
      <button v-if="day || state || trigger || kind" @click="day = state = trigger = kind = ''">
        清空筛选
      </button>
      <span>共 {{ filtered.length }} 条</span>
      <button @click="emit('refresh')">刷新</button>
    </div>
    <div class="scroll table-pane">
      <table v-if="filtered.length" aria-label="采集历史">
        <thead>
          <tr>
            <th>执行时间</th>
            <th>任务类型</th>
            <th>触发方式</th>
            <th>执行结果</th>
            <th>操作</th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="(r, i) in filtered"
            :key="r.batch ? `batch-${r.batch.id}` : r.post ? `post-${r.post.id}` : `op-${i}`"
            @click="inspect(r)"
          >
            <td>{{ date(r.started) }}</td>
            <td>{{ r.kind }}</td>
            <td>{{ triggerName[r.trigger] }}</td>
            <td class="result">
              <span v-if="!r.op && r.status !== '全部成功'" class="warn">{{ r.status }} · </span>
              <span :class="{ warn: r.op && r.status !== '全部成功' }">{{ r.result }}</span>
              <span v-if="r.op" class="target" :title="r.op.target"> · {{ r.op.target }}</span>
            </td>
            <td>
              <button
                v-if="r.batch?.media.remaining"
                class="repair"
                :disabled="disabled"
                @click.stop="emit('repair', r.batch)"
              >
                {{ repairing === r.batch.id ? '补采中…' : '补采媒体' }}
              </button>
              <button @click.stop="inspect(r)">查看详情</button>
            </td>
          </tr>
        </tbody>
      </table>
      <p v-else>{{ rows.length ? '没有符合筛选条件的任务。' : '暂无历史记录。' }}</p>
    </div>
  </div>
</template>

<style scoped>
.x-history {
  min-height: 0;
  display: flex;
  flex-direction: column;
}
:where(.x-history) .tools {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  padding: 10px var(--page-gutter);
  gap: 8px;
  color: var(--muted);
  font-size: 12px;
}
:where(.x-history) .tools > span {
  margin-left: auto;
}
:where(.x-history) .tools > button {
  height: 30px;
}
:where(.x-history) .scroll {
  overflow: auto;
  border-top: 1px solid var(--line);
}
:where(.x-history) table {
  min-width: 750px;
}
:where(.x-history) th:first-child {
  width: 175px;
}
:where(.x-history) th:nth-child(2),
:where(.x-history) th:nth-child(3) {
  width: 86px;
}
:where(.x-history) th:nth-child(4),
:where(.x-history) .result {
  text-align: left;
  width: auto;
}
:where(.x-history) th:last-child {
  width: 180px;
}
:where(.x-history) .result {
  white-space: normal;
  line-height: 1.6;
  overflow-wrap: anywhere;
}
:where(.x-history) .target {
  color: var(--muted);
}
:where(.x-history) .repair {
  color: var(--accent);
  margin-right: 8px;
}
:where(.x-history) p {
  color: var(--muted);
  padding: 20px var(--page-gutter);
  text-align: center;
}
</style>
