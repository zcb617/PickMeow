<script setup lang="ts">
import { computed } from 'vue';
import type { BilibiliMetricHistory, BilibiliVideo } from '../api/bilibili';
import { formatBilibiliCount } from './bilibiliVideoView';
import { formatVideoObservation } from './videoView';
const props = defineProps<{
  history?: BilibiliMetricHistory;
  summary: BilibiliVideo;
  loading: boolean;
  error: string;
}>();
const emit = defineEmits<{ retry: [] }>();
const labels = { views: '播放', likes: '点赞', comments: '评论' } as const;
const latest = computed(() => props.history?.latest ?? props.summary.metrics);
const updated = computed(
  () =>
    props.history?.snapshots[0]?.observedMs ??
    Math.max(...Object.values(latest.value).flatMap(value => (value ? [value.observedMs] : []))),
);
</script>
<template>
  <details>
    <summary class="metrics" title="展开互动历史">
      <span v-for="(label, key) in labels" :key="key"
        >{{ label }} {{ formatBilibiliCount(latest[key]?.count) }}</span
      >
      <span v-if="Number.isFinite(updated)">数据更新于：{{ formatVideoObservation(updated) }}</span>
      <span v-else-if="loading">正在读取互动历史…</span>
      <span v-else>暂无互动数据</span>
    </summary>
    <div v-if="error" class="hint" role="alert">
      {{ error }} <button type="button" class="link" @click="emit('retry')">重试读取</button>
    </div>
    <table v-else-if="history?.snapshots.length" aria-label="B 站互动历史">
      <thead>
        <tr>
          <th>更新时间</th>
          <th>播放</th>
          <th>点赞</th>
          <th>评论</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="(snapshot, i) in history.snapshots" :key="i">
          <td>{{ formatVideoObservation(snapshot.observedMs) }}</td>
          <td v-for="(_, key) in labels" :key="key">
            {{ formatBilibiliCount(snapshot.values[key]) }}
          </td>
        </tr>
      </tbody>
    </table>
    <p v-else-if="!loading">暂无成功观测记录。</p>
  </details>
</template>
