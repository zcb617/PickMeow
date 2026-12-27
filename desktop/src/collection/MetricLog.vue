<script setup lang="ts">
import type { Review } from '../api/batch';
import { date } from './batchView';
defineProps<{ review: Review; live?: boolean }>();
const emit = defineEmits<{ article: [string] }>();
</script>

<template>
  <div class="metric-log">
    <div>
      <strong>互动更新</strong>　已处理
      {{ review.success + review.failures.length + review.skipped }} / {{ review.planned }} 篇 ·
      成功 {{ review.success }} ·
      <span :class="{ warn: review.failures.length }">失败 {{ review.failures.length }}</span> ·
      跳过 {{ review.skipped }}
      <progress
        v-if="live && review.planned"
        :value="review.success + review.failures.length + review.skipped"
        :max="review.planned"
      />
    </div>
    <div v-for="f in review.failures" :key="`${f.id}-${f.at}`" class="entry">
      {{ date(f.at) }}　更新互动数据失败　<button @click="emit('article', f.id)">
        {{ f.title }}
      </button>
      · {{ f.message }}
    </div>
  </div>
</template>

<style scoped>
.metric-log {
  padding: 8px var(--page-gutter);
  font-size: 12px;
  overflow: auto;
  max-height: 180px;
  flex-shrink: 0;
}
.entry {
  margin-top: 4px;
  overflow-wrap: anywhere;
  color: var(--muted);
}
button {
  color: var(--accent);
  text-align: left;
  padding: 0;
  border: none;
}
button:hover {
  text-decoration: underline;
}
progress {
  display: block;
  width: 100%;
  height: 6px;
  margin-top: 6px;
  border: none;
  border-radius: 4px;
  overflow: hidden;
  appearance: none;
  accent-color: var(--accent);
}
progress::-webkit-progress-bar {
  background: #d4e1ef;
}
progress::-webkit-progress-value {
  background: var(--accent);
}
</style>
