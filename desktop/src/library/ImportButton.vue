<script setup lang="ts">
import { computed, ref } from 'vue';
import { importArchive, type Progress, type Report } from '../api/library';

const emit = defineEmits<{ imported: [] }>();
const busy = ref(false);
const progress = ref<Progress>();
const report = ref<Report>();
const failure = ref('');
const dialog = ref<HTMLDialogElement>();
const label = computed(() => {
  if (!busy.value) return '导入归档';
  const p = progress.value;
  return p ? `导入中 ${p.added + p.updated + p.skipped + p.failed}/${p.total}` : '选择目录…';
});

async function start() {
  if (busy.value) return;
  busy.value = true;
  progress.value = undefined;
  failure.value = '';
  try {
    const result = await importArchive(p => {
      progress.value = p;
    });
    if (!result) return;
    report.value = result;
    emit('imported');
  } catch (err) {
    failure.value = String(err);
  } finally {
    busy.value = false;
  }
  dialog.value?.showModal();
}
</script>

<template>
  <button class="primary" :disabled="busy" @click="start">{{ label }}</button>
  <Teleport to="body">
    <dialog ref="dialog" aria-labelledby="report-title">
      <h2 id="report-title">{{ failure ? '无法导入归档' : '导入完成' }}</h2>
      <p v-if="failure" class="notice">{{ failure }}</p>
      <template v-else-if="report">
        <p>{{ report.root }}</p>
        <div class="counts">
          <strong>共 {{ report.total }} 个目录</strong>
          <span>新增 {{ report.added }}</span
          ><span>更新 {{ report.updated }}</span> <span>跳过 {{ report.skipped }}</span
          ><span :class="{ warn: report.failed }">失败 {{ report.failed }}</span>
        </div>
        <ul v-if="report.issues.length">
          <li v-for="issue in report.issues" :key="issue">{{ issue }}</li>
        </ul>
        <p>原文和媒体仍保存在原目录。缺少媒体的文章可在列表中筛选查看。</p>
      </template>
      <form method="dialog"><button class="primary" autofocus>关闭</button></form>
    </dialog>
  </Teleport>
</template>

<style scoped>
dialog {
  width: 460px;
  max-height: 75vh;
  border: 1px solid var(--line);
  border-radius: 6px;
  padding: 18px 22px;
  color: var(--text);
  overflow-wrap: anywhere;
}
dialog::backdrop {
  background: #172c4538;
}
h2 {
  font-size: 16px;
  margin: 0;
}
p {
  color: var(--muted);
  font-size: 12px;
}
.counts {
  display: flex;
  flex-wrap: wrap;
  gap: 10px;
  justify-content: space-between;
  border-block: 1px solid var(--line);
  padding: 12px 0;
}
ul {
  max-height: 30vh;
  overflow-y: auto;
  padding-left: 18px;
  font-size: 12px;
}
li + li {
  margin-top: 6px;
}
form {
  text-align: right;
}
</style>
