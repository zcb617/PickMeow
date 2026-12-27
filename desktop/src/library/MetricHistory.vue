<script setup lang="ts">
import { computed, ref } from 'vue';
import type { MetricHistory } from '../api/library';

const props = defineProps<{ history: MetricHistory }>();
const open = ref(false);
const names = ['浏览', '点赞', '公开收藏', '回复', '转发'];
const last = computed(() => props.history.rows[0]?.at);
function stamp(ms: number, long = false) {
  const d = new Date(ms);
  const [y, m, day, h, min, s] = [
    d.getFullYear(),
    d.getMonth() + 1,
    d.getDate(),
    d.getHours(),
    d.getMinutes(),
    d.getSeconds(),
  ].map(n => String(n).padStart(2, '0'));
  return long
    ? `${y} 年 ${m} 月 ${day} 日 ${h} 时 ${min} 分 ${s} 秒`
    : `${y}-${m}-${day} ${h}:${min}:${s}`;
}
function display(value?: string | null) {
  return value?.replace(/\B(?=(\d{3})+(?!\d))/g, ',') ?? '—';
}
</script>

<template>
  <button class="metrics" :aria-expanded="open" title="查看或收起互动历史" @click="open = !open">
    <span v-for="(value, i) in history.latest" :key="i"
      >{{ names[i] }}
      <span v-if="value && value[1] !== last" class="old" :title="`上次获取：${stamp(value[1])}`">{{
        display(value[0])
      }}</span>
      <span v-else>{{ display(value?.[0]) }}</span>
    </span>
    <span>{{ last == null ? '暂无互动数据' : `数据更新于：${stamp(last, true)}` }}</span>
  </button>
  <div v-if="open" class="history">
    <table v-if="history.rows.length" aria-label="互动历史">
      <thead>
        <tr>
          <th>实际观测时间</th>
          <th v-for="name in names" :key="name">{{ name }}</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="row in history.rows" :key="row.at">
          <td>{{ stamp(row.at) }}</td>
          <td v-for="(value, i) in row.values" :key="i">{{ display(value) }}</td>
        </tr>
      </tbody>
    </table>
    <span v-else>暂无成功观测记录</span>
  </div>
</template>

<style scoped>
.metrics {
  display: flex;
  width: 100%;
  flex-wrap: wrap;
  gap: 2px 12px;
  color: var(--muted);
  font-size: 12px;
  margin: 6px 0;
  padding: 2px 0;
  text-align: left;
  border: none;
}
.metrics[aria-expanded='true'] {
  background: #f1f5fa;
}
.old {
  color: #c52222;
}
.history {
  overflow: auto;
  max-height: 230px;
  margin-bottom: 10px;
  color: var(--muted);
}
table {
  table-layout: auto;
  font-variant-numeric: tabular-nums;
}
th,
td {
  width: auto;
  padding: 5px 7px;
  text-align: right;
  font-size: 12px;
}
th:first-child,
td:first-child {
  text-align: left;
}
tbody tr {
  cursor: auto;
}
</style>
