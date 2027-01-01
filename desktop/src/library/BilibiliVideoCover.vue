<script setup lang="ts">
import { onUnmounted, ref, watch } from 'vue';
import { getBilibiliCover } from '../api/bilibili';
import { formatVideoDuration } from './videoView';

const props = defineProps<{ bvid: string; hasCover: boolean; durationMs: number | null }>();
const cover = ref<HTMLElement>();
const url = ref('');
const unavailable = ref(false);
watch(
  [cover, () => props.bvid, () => props.hasCover],
  ([el, bvid, hasCover], _, cleanup) => {
    let stale = false;
    let objectUrl = '';
    url.value = '';
    unavailable.value = !hasCover;
    const observer = new IntersectionObserver(
      entries => {
        if (!entries.some(entry => entry.isIntersecting)) return;
        observer.disconnect();
        void getBilibiliCover(bvid)
          .then(bytes => {
            if (stale) return;
            if (bytes.byteLength) {
              objectUrl = URL.createObjectURL(new Blob([bytes]));
              url.value = objectUrl;
            } else unavailable.value = true;
          })
          .catch(() => {
            if (!stale) unavailable.value = true;
          });
      },
      { rootMargin: '120px' },
    );
    if (el && hasCover) observer.observe(el);
    cleanup(() => {
      stale = true;
      observer.disconnect();
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    });
  },
  { flush: 'post', immediate: true },
);
// Watch cleanup releases the active URL both on source changes and scope disposal.
onUnmounted(() => {
  url.value = '';
});
</script>

<template>
  <span ref="cover" class="cover" aria-hidden="true">
    <img v-if="url && !unavailable" :src="url" alt="" @error="unavailable = true" />
    <small v-else-if="unavailable" class="cover-placeholder">暂无封面</small>
    <slot />
    <span v-if="durationMs !== null" class="duration">{{ formatVideoDuration(durationMs) }}</span>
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
