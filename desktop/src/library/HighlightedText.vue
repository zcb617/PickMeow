<script setup lang="ts">
import { computed } from 'vue';

const props = defineProps<{ text: string; spans?: [number, number][] }>();
const parts = computed(() => {
  if (!props.spans?.length) return [props.text];
  const chars = Array.from(props.text);
  const result: string[] = [];
  let cursor = 0;
  for (const [start, end] of props.spans) {
    result.push(chars.slice(cursor, start).join(''), chars.slice(start, end).join(''));
    cursor = end;
  }
  result.push(chars.slice(cursor).join(''));
  return result;
});
</script>

<template>
  <template v-for="(part, i) in parts" :key="i"
    ><mark v-if="i % 2">{{ part }}</mark
    ><template v-else>{{ part }}</template></template
  >
</template>
