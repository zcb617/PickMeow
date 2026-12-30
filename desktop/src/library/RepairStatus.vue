<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue';
import type { RepairProgress } from '../api/library';

defineProps<{ title: string; progress?: RepairProgress; waiting?: boolean }>();
const started = performance.now();
const seconds = ref(0);
let timer: ReturnType<typeof setInterval>;
onMounted(() => {
  timer = setInterval(() => {
    seconds.value = Math.floor((performance.now() - started) / 1000);
  }, 1000);
});
onUnmounted(() => clearInterval(timer));
const elapsed = computed(
  () => `${Math.floor(seconds.value / 60)}:${String(seconds.value % 60).padStart(2, '0')}`,
);
</script>

<template>
  <div class="repair">
    <div class="top">
      <strong>补采缺失媒体</strong><span class="title" :title="title">{{ title }}</span>
      <span>已用时 {{ elapsed }}</span>
    </div>
    <div role="status">
      <template v-if="waiting">等待浏览器使用权</template>
      <template v-else-if="progress?.phase === 'downloading'">
        正在处理第 {{ progress.done + 1 }} / {{ progress.total }} 项 · {{ progress.item }}
        <span class="counts"
          >已下载 {{ progress.done - progress.failed }} 项<span v-if="progress.failed" class="warn">
            · 失败 {{ progress.failed }} 项</span
          ></span
        >
      </template>
      <template v-else-if="progress?.phase === 'verifying'">正在打开原帖，核对媒体位置…</template>
      <template v-else-if="progress?.phase === 'connecting'">正在连接浏览器…</template>
      <template v-else-if="progress?.phase === 'saving'"
        >已下载 {{ progress.downloaded }} / {{ progress.total }} 项，正在保存并刷新文章…</template
      >
      <template v-else>正在检查本地归档…</template>
    </div>
    <progress
      v-if="progress?.phase === 'downloading'"
      aria-label="已处理媒体数量"
      :value="progress.done"
      :max="progress.total"
    />
    <progress v-else aria-label="补采处理中" />
  </div>
</template>

<style scoped>
.repair {
  padding: 8px var(--page-gutter) 10px;
  background: #eef4fb;
  color: var(--accent);
  font-size: 12px;
  font-variant-numeric: tabular-nums;
}
.top {
  display: flex;
  align-items: center;
  gap: 12px;
  margin-bottom: 4px;
  color: var(--muted);
}
strong {
  color: var(--text);
}
.title {
  flex: 1;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.counts {
  margin-left: 14px;
}
progress {
  display: block;
  width: 100%;
  height: 6px;
  margin-top: 7px;
  border: none;
  border-radius: 4px;
  overflow: hidden;
  accent-color: var(--accent);
}
progress::-webkit-progress-bar {
  background: #d4e1ef;
}
progress::-webkit-progress-value {
  background: var(--accent);
}
progress:indeterminate,
progress[value='0'] {
  appearance: none;
  background: linear-gradient(90deg, #d4e1ef 30%, #829fbe 50%, #d4e1ef 70%) 0 0 / 200% 100%;
  animation: waiting 1.6s linear infinite;
}
progress:indeterminate::-webkit-progress-bar,
progress[value='0']::-webkit-progress-bar {
  background: transparent;
}
@keyframes waiting {
  to {
    background-position: -200% 0;
  }
}
@media (prefers-reduced-motion: reduce) {
  progress {
    animation: none !important;
  }
}
</style>
