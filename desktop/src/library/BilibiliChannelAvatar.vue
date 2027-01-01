<script setup lang="ts">
import { computed, ref, watch } from 'vue';
const props = defineProps<{ channelId: string; name: string; src?: string }>();
const colors = ['#2c6aa0', '#2d7a64', '#8d5330'];
const background = computed(() => {
  let index = 0;
  for (const char of props.channelId) index = (index * 31 + char.charCodeAt(0)) % colors.length;
  return colors[index];
});
const failed = ref(false);
watch(
  () => props.src,
  () => {
    failed.value = false;
  },
);
</script>
<template>
  <img v-if="src && !failed" class="avatar" :src="src" alt="" @error="failed = true" />
  <span v-else class="avatar" :style="{ background }" aria-hidden="true">{{
    Array.from(name)[0] ?? ''
  }}</span>
</template>
