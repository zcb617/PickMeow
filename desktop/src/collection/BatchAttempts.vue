<script setup lang="ts">
import { onUnmounted, ref, watch } from 'vue';
import { batchScreenshot, type Attempt, type LiveAttempt } from '../api/batch';
import { attemptResult, collectionRange, date, missingMedia } from './batchView';

const props = defineProps<{ logs: (Attempt | LiveAttempt)[]; id?: number }>();
const expanded = ref(new Set<number>());
const itemName = { paywall: '付费跳过', failed: '采集失败', missing_media: '缺媒体' };
const caption = ref('');
const preview = ref<HTMLDialogElement>();
watch([() => props.id, () => props.logs.length === 0], () => expanded.value.clear());
function unaccounted(log: Attempt | LiveAttempt) {
  const r = log.report;
  return r ? Math.max(0, r.found - r.added - r.existing - r.skipped - r.failed) : 0;
}
function rowKey(log: Attempt | LiveAttempt, i: number) {
  return 'sequence' in log ? log.sequence : props.logs.length - i;
}
function toggle(key: number) {
  if (!expanded.value.delete(key)) expanded.value.add(key);
}
function label(log: Attempt, index: number) {
  return log.image_labels[index] || `查看截图${log.images > 1 ? ` ${index + 1}` : ''}`;
}
function postUrl(url: string) {
  return /^https:\/\/x\.com\/[A-Za-z0-9_]{1,15}\/status\/\d{1,20}$/.test(url) ? url : undefined;
}
const image = ref('');
const message = ref('');
let request = 0;
function clear() {
  request++;
  if (image.value) URL.revokeObjectURL(image.value);
  image.value = '';
}
onUnmounted(clear);
async function show(log: Attempt, index: number) {
  if (!props.id) return;
  caption.value = label(log, index);
  clear();
  const token = request;
  message.value = '正在读取截图…';
  preview.value?.showModal();
  try {
    const bytes = await batchScreenshot(props.id, log.sequence, index);
    if (token === request)
      image.value = URL.createObjectURL(new Blob([bytes], { type: 'image/jpeg' }));
  } catch (e) {
    if (token === request) message.value = String(e);
  }
}
</script>

<template>
  <div class="records table-pane">
    <table aria-label="采集执行明细">
      <thead>
        <tr>
          <th>作者</th>
          <th>本次结果</th>
          <th>发现</th>
          <th>入库</th>
          <th>已有</th>
          <th>跳过</th>
          <th>采集区间 / 说明</th>
        </tr>
      </thead>
      <tbody>
        <template v-for="(log, i) in logs" :key="rowKey(log, i)">
          <tr>
            <td>
              @{{ log.handle }}<small v-if="'at' in log">{{ date(log.at) }}</small>
            </td>
            <td :class="{ warn: log.message }">
              {{ attemptResult(log) }}
            </td>
            <td>{{ log.report?.found ?? '—' }}</td>
            <td>{{ log.report?.added ?? '—' }}</td>
            <td>{{ log.report?.existing ?? '—' }}</td>
            <td>{{ log.report?.skipped ?? '—' }}</td>
            <td>
              <div v-if="log.report">{{ collectionRange(log.report) }}</div>
              <div v-if="log.report?.skipped">跳过 {{ log.report.skipped }} 篇（付费订阅专属）</div>
              <div v-if="log.report?.failed" class="warn">
                失败未入库 {{ log.report.failed }} 篇
              </div>
              <div v-if="unaccounted(log)" class="warn">
                另有 {{ unaccounted(log) }} 篇未处理或旧记录未注明结果
              </div>
              <div v-if="log.report?.partial" class="warn">
                {{ missingMedia(log.report.partial, log.report.missing_items) }}
              </div>
              <div v-if="log.message" class="warn">{{ log.message }}</div>
              <button
                v-if="log.report?.items.length"
                :aria-expanded="expanded.has(rowKey(log, i))"
                @click="toggle(rowKey(log, i))"
              >
                {{
                  expanded.has(rowKey(log, i))
                    ? '收起明细'
                    : `展开明细（${log.report.items.length} 篇）`
                }}
              </button>
              <template v-if="'images' in log">
                <button
                  v-for="n in log.images"
                  :key="n"
                  :title="label(log, n - 1)"
                  @click="show(log, n - 1)"
                >
                  查看截图{{ log.images > 1 ? ` ${n}` : '' }}
                </button>
              </template>
            </td>
          </tr>
          <tr v-if="log.report?.items.length && expanded.has(rowKey(log, i))">
            <td colspan="7">
              <div class="issue" v-for="item in log.report.items" :key="item.id">
                <b :class="{ warn: item.kind !== 'paywall' }">{{ itemName[item.kind] }}</b>
                <span>{{ item.title || `帖子 ${item.id}` }}</span>
                <span>{{ item.reason }}</span>
                <a
                  v-if="postUrl(item.url)"
                  :href="postUrl(item.url)"
                  target="_blank"
                  rel="noopener noreferrer"
                  >打开原帖</a
                >
              </div>
            </td>
          </tr>
        </template>
      </tbody>
    </table>
    <p v-if="!logs.length">暂无已完成的执行明细</p>
    <dialog ref="preview" aria-label="采集失败截图" @close="clear">
      <div>
        <strong>采集失败截图 · {{ caption }}</strong
        ><button @click="preview?.close()">关闭</button>
      </div>
      <img v-if="image" :src="image" alt="采集失败时的浏览器页面" />
      <p v-else>{{ message }}</p>
    </dialog>
  </div>
</template>

<style scoped>
.records {
  overflow: auto;
  flex: 1;
  border-top: 1px solid var(--line);
}
table {
  min-width: 780px;
}
th:nth-child(2) {
  width: 148px;
}
td:nth-child(2) {
  white-space: normal;
}
th:last-child {
  width: 35%;
}
:is(td, th):nth-child(3) {
  text-align: right;
}
:is(td, th):last-child,
td:first-child {
  text-align: left;
  white-space: normal;
  overflow-wrap: anywhere;
}
small {
  display: block;
  color: var(--muted);
  font-size: 11px;
  background: transparent;
  padding: 0;
}
tbody tr {
  cursor: auto;
}
.issue {
  display: grid;
  grid-template-columns: 68px 1fr 2fr 62px;
  gap: 12px;
  padding: 8px 12px;
  font-weight: normal;
  white-space: normal;
  overflow-wrap: anywhere;
}
.issue + .issue {
  border-top: 1px solid var(--line);
}
.issue a {
  color: var(--accent);
}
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
