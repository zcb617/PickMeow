<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue';
import { getYoutubeCover } from '../api/youtube';
import { formatYoutubeDuration } from './youtubeVideoView';

const props = defineProps<{ id: string; hasCover: boolean; durationMs: number | null }>();
const cover = ref<HTMLElement>();
const url = ref('');
const unavailable = ref(!props.hasCover);
let observer: IntersectionObserver | undefined;
let disposed = false;

async function load() {
  try {
    const bytes = await getYoutubeCover(props.id);
    if (disposed) return;
    if (bytes.byteLength) url.value = URL.createObjectURL(new Blob([bytes]));
    else unavailable.value = true;
  } catch {
    if (!disposed) unavailable.value = true;
  }
}

onMounted(() => {
  if (!props.hasCover || !cover.value) return;
  observer = new IntersectionObserver(
    entries => {
      if (!entries.some(entry => entry.isIntersecting)) return;
      observer?.disconnect();
      void load();
    },
    { rootMargin: '120px' },
  );
  observer.observe(cover.value);
});
onUnmounted(() => {
  disposed = true;
  observer?.disconnect();
  if (url.value) URL.revokeObjectURL(url.value);
});
</script>

<template>
  <span ref="cover" class="cover" aria-hidden="true">
    <img v-if="url && !unavailable" :src="url" alt="" @error="unavailable = true" />
    <small v-else-if="unavailable" class="cover-placeholder">暂无封面</small>
    <span v-if="durationMs !== null" class="duration">{{ formatYoutubeDuration(durationMs) }}</span>
  </span>
</template>

<style scoped>
.cover-placeholder {
  position: absolute;
  inset: 0;
  display: grid;
  place-items: center;
}
</style>
