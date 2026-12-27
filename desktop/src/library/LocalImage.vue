<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue';
import { getCover, getMedia, getVersionCover, getVersionMedia } from '../api/library';

const props = defineProps<{ id: string; versionId?: number; position: number | 'cover' }>();
const container = ref<HTMLElement>();
const src = ref('');
const failed = ref(false);
let disposed = false;
let observer: IntersectionObserver | undefined;

async function load() {
  try {
    const bytes =
      props.position === 'cover'
        ? props.versionId != null
          ? await getVersionCover(props.id, props.versionId)
          : await getCover(props.id)
        : props.versionId != null
          ? await getVersionMedia(props.id, props.versionId, props.position)
          : await getMedia(props.id, props.position);
    if (!disposed && bytes.byteLength) src.value = URL.createObjectURL(new Blob([bytes]));
  } catch {
    if (!disposed) failed.value = true;
  }
}

onMounted(() => {
  if (props.position === 'cover') return void load();
  observer = new IntersectionObserver(
    entries => {
      if (!entries.some(entry => entry.isIntersecting)) return;
      observer?.disconnect();
      void load();
    },
    { rootMargin: '250px' },
  );
  observer.observe(container.value!);
});

onUnmounted(() => {
  disposed = true;
  observer?.disconnect();
  if (src.value) URL.revokeObjectURL(src.value);
});
</script>

<template>
  <figure
    v-if="position !== 'cover' || src || failed"
    ref="container"
    :class="{ cover: position === 'cover' }"
  >
    <div v-if="failed" class="notice">
      {{
        position === 'cover'
          ? '封面无法读取，请检查本地归档。'
          : '图片无法读取，请检查本地文件后重新导入。'
      }}
    </div>
    <img
      v-else-if="src"
      :src="src"
      :alt="position === 'cover' ? '文章封面' : '正文配图'"
      @error="failed = true"
    />
    <div v-else class="placeholder">正在读取配图…</div>
  </figure>
</template>

<style scoped>
figure {
  margin: 12px 0;
}
.cover {
  margin-top: 0;
}
img {
  display: block;
  max-width: 100%;
  height: auto;
  margin: auto;
}
.placeholder {
  text-align: center;
  padding: 60px 0;
  color: var(--muted);
  background: #f6f8fa;
}
</style>
