<script setup lang="ts">
import type { SearchHit } from '../api/library';

defineProps<{ snippet?: SearchHit['snippet'] }>();
const labels = { handle: '账号', excerpt: '摘录', body: '正文' };
</script>

<template>
  <div v-if="snippet" class="snippet" :title="snippet.before + snippet.matched + snippet.after">
    {{ labels[snippet.field] }} · {{ snippet.before }}<mark>{{ snippet.matched }}</mark
    >{{ snippet.after }}
  </div>
</template>

<style scoped>
.snippet {
  margin-top: 3px;
  color: var(--muted);
  font-size: 12px;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
</style>
