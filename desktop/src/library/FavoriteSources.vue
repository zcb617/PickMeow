<script setup lang="ts">
import BilibiliIcon from './BilibiliIcon.vue';
const labels = {
  articles: 'X 长文',
  posts: 'X 短文',
  youtube: 'YouTube',
  bilibili: 'B 站',
} as const;
type Source = keyof typeof labels;
defineProps<{ source: Source; counts: Record<Source, number | null> }>();
const emit = defineEmits<{ select: [source: Source] }>();
</script>

<template>
  <header class="favhead">
    <strong>我的收藏</strong>
    <div class="sources" role="group" aria-label="收藏来源">
      <button
        v-for="(label, key) in labels"
        :key="key"
        type="button"
        :class="source === key ? 'tab on' : 'tab'"
        :aria-pressed="source === key"
        :aria-label="`${label} ${counts[key] ?? '—'}`"
        @click="emit('select', key)"
      >
        <svg v-if="key === 'youtube'" viewBox="0 0 28 20" width="22" height="16" aria-hidden="true">
          <rect width="28" height="20" rx="6" fill="#f03" />
          <path fill="white" d="M11 5.5v9l8-4.5z" /></svg
        ><BilibiliIcon v-else-if="key === 'bilibili'" />{{ `${label} `
        }}<span
          :id="key === 'articles' ? 'x-total' : key === 'youtube' ? 'video-total' : undefined"
          >{{ counts[key] ?? '—' }}</span
        >
      </button>
    </div>
  </header>
</template>
