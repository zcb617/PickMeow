<script setup lang="ts">
import { onUnmounted, ref } from 'vue';
const caption = ref('');
const preview = ref<HTMLDialogElement>();
const image = ref('');
const message = ref('');
let request = 0;
function clear() {
  request++;
  if (image.value) URL.revokeObjectURL(image.value);
  image.value = '';
}
onUnmounted(clear);
async function show(title: string, response: Promise<ArrayBuffer>) {
  caption.value = title;
  clear();
  const token = request;
  message.value = '正在读取截图…';
  preview.value?.showModal();
  try {
    const bytes = await response;
    if (token === request)
      image.value = URL.createObjectURL(new Blob([bytes], { type: 'image/jpeg' }));
  } catch (e) {
    if (token === request) message.value = String(e);
  }
}
defineExpose({ show });
</script>
<template>
  <dialog ref="preview" aria-label="采集失败截图" @close="clear">
    <div>
      <strong>采集失败截图 · {{ caption }}</strong
      ><button @click="preview?.close()">关闭</button>
    </div>
    <img v-if="image" :src="image" alt="采集失败时的浏览器页面" />
    <p v-else>{{ message }}</p>
  </dialog>
</template>
<style scoped>
button {
  margin: 4px 4px 0 0;
  color: var(--accent);
}
p {
  padding: 12px 18px;
  color: var(--muted);
}
dialog {
  border: none;
  border-radius: 8px;
  color: var(--text);
  min-width: 300px;
}
dialog::backdrop {
  background: #14253880;
}
dialog > div {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 12px;
}
img {
  display: block;
  max-width: 90vw;
  max-height: 78vh;
}
</style>
