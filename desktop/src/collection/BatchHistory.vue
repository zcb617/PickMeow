<script setup lang="ts">
import { computed, ref } from 'vue';
import type { BatchRecord, Operation, PostTask } from '../api/batch';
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
const props = defineProps<{
  records: BatchRecord[];
  posts: PostTask[];
  operations: Operation[];
  disabled: boolean;
  repairing?: number;
}>();
const emit = defineEmits<{
  details: [record: BatchRecord];
  post: [task: PostTask];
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
  ...Object.entries(taskName).map(([value, label]) => ({ value, label })),
];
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
    ...props.records.map(batch => ({
      batch,
      post: null,
      op: null,
      started: batch.started,
      kind: 'collect' as const,
      trigger: batch.trigger,
      status: batchStatus(batch),
      result: batchResult(batch),
    })),
    ...props.posts.map(post => ({
      batch: null,
      post,
      op: null,
      started: post.started,
      kind: 'post' as const,
      trigger: post.trigger,
      status: batchStatusName[post.status],
      result: postResult(post),
    })),
    ...props.operations.map(op => ({
      post: null,
      batch: null,
      op,
      started: op.started,
      kind: taskType(op),
      trigger: 'manual' as const,
      status: operationStatus[op.outcome],
      result: operationResult(op),
    })),
  ].sort((a, b) => b.started - a.started),
);
const filtered = computed(() =>
  rows.value.filter(r => {
    if (kind.value && kind.value !== r.kind) return false;
    if (trigger.value && trigger.value !== r.trigger) return false;
    if (state.value && state.value !== r.status) return false;
    if (!day.value) return true;
    return +new Date(`${day.value}T00:00:00`) === new Date(r.started).setHours(0, 0, 0, 0);
  }),
);
function inspect(row: (typeof rows.value)[number]) {
  if (row.batch) emit('details', row.batch);
  else if (row.post) emit('post', row.post);
  else emit('operation', row.op);
}
</script>

<template>
  <div class="history">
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
            <td>{{ taskName[r.kind] }}</td>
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
.history {
  min-height: 0;
  display: flex;
  flex-direction: column;
}
.tools {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  padding: 10px var(--page-gutter);
  gap: 8px;
  color: var(--muted);
  font-size: 12px;
}
.tools > span {
  margin-left: auto;
}
.tools > button {
  height: 30px;
}
.scroll {
  overflow: auto;
  border-top: 1px solid var(--line);
}
table {
  min-width: 750px;
}
th:first-child {
  width: 175px;
}
th:nth-child(2),
th:nth-child(3) {
  width: 86px;
}
th:nth-child(4),
.result {
  text-align: left;
  width: auto;
}
th:last-child {
  width: 180px;
}
.result {
  white-space: normal;
  line-height: 1.6;
  overflow-wrap: anywhere;
}
.target {
  color: var(--muted);
}
.repair {
  color: var(--accent);
  margin-right: 8px;
}
p {
  color: var(--muted);
  padding: 20px var(--page-gutter);
  text-align: center;
}
</style>
