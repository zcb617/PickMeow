<script setup lang="ts">
import { ref } from 'vue';
import { syncHarness, type HarnessItemDto, type HarnessOverviewDto } from './api/service';

const props = defineProps<{ refreshHarness: () => Promise<void> }>();
const emit = defineEmits<{ api: [] }>();
const dialog = ref<HTMLDialogElement>();
const items = ref<HarnessItemDto[]>([]);
const ready = ref(false);
const busy = ref(false);
const finished = ref(false);
const successes = ref<HarnessItemDto[]>([]);
const failures = ref<{ item: HarnessItemDto; error: string }[]>([]);
let currentVersion = '';

function open(overview: HarnessOverviewDto, version: string) {
  items.value = overview.items.filter(item => item.status === 'outdated');
  ready.value = overview.ready;
  currentVersion = version;
  finished.value = false;
  successes.value = [];
  failures.value = [];
  dialog.value?.showModal();
}
defineExpose({ open });

function close(goToApi = false) {
  if (busy.value) return;
  if (!finished.value || failures.value.length || goToApi) {
    localStorage.setItem('harness.updatePrompt.dismissedVersion', currentVersion);
  }
  dialog.value?.close();
  if (goToApi) emit('api');
}
function cancel(event: Event) {
  event.preventDefault();
  close();
}
async function update() {
  if (busy.value || !ready.value) return;
  const targets = finished.value ? failures.value.map(failure => failure.item) : items.value;
  busy.value = true;
  const failed: typeof failures.value = [];
  for (const item of targets) {
    try {
      const result = await syncHarness(item.kind);
      if (result.status === 'synced') successes.value.push(result);
      else {
        failed.push({
          item,
          error: result.error || result.reasons.join(' · ') || '同步失败',
        });
      }
    } catch (reason) {
      failed.push({ item, error: String(reason) });
    }
  }
  await props.refreshHarness();
  failures.value = failed;
  finished.value = true;
  busy.value = false;
}
</script>

<template>
  <dialog
    ref="dialog"
    class="harness-update-dialog"
    aria-labelledby="harness-update-title"
    @cancel="cancel"
  >
    <header><h2 id="harness-update-title">代理配置有更新</h2></header>
    <div class="body" aria-live="polite">
      <template v-if="!finished">
        <p>检测到已接入的 AI 代理配置或内置 Skill 有更新，更新后代理即可使用最新能力。</p>
        <ul>
          <li v-for="item in items" :key="item.kind">
            <strong>{{ item.name }}</strong><span>{{ item.reasons.join(' · ') }}</span>
          </li>
        </ul>
        <p v-if="!ready" class="warning">
          接口服务尚未保存有效的访问 Token（至少 16 位），请先前往「接口服务」完善配置后再更新。
        </p>
      </template>
      <template v-else-if="!failures.length">
        <p class="success">
          已更新 {{ successes.length }} 个代理配置（{{
            successes.map(item => item.name).join('、')
          }}），请重新加载对应客户端以生效。
        </p>
      </template>
      <template v-else>
        <p>已更新 {{ successes.length }} 个，{{ failures.length }} 个未完成</p>
        <ul>
          <li v-for="failure in failures" :key="failure.item.kind">
            <strong>{{ failure.item.name }}</strong><span role="alert">{{ failure.error }}</span>
          </li>
        </ul>
      </template>
      <p v-if="busy">正在更新代理配置…</p>
    </div>
    <footer>
      <template v-if="finished && !failures.length">
        <button class="primary" :disabled="busy" @click="close()">知道了</button>
      </template>
      <template v-else>
        <button :disabled="busy" @click="close()">{{ finished ? '关闭' : '稍后再说' }}</button>
        <button :class="{ primary: !ready }" :disabled="busy" @click="close(true)">
          前往接口服务
        </button>
        <button v-if="ready" class="primary" :disabled="busy" @click="update">
          {{ finished ? '重试失败项' : '立即更新已接入代理' }}
        </button>
      </template>
    </footer>
  </dialog>
</template>

<style scoped>
.harness-update-dialog {
  width: min(460px, 92vw);
  max-height: 90vh;
  margin: auto;
  padding: 0;
  border: 1px solid var(--line);
  border-radius: 8px;
  color: var(--text);
  box-shadow: 0 16px 48px #172c4530;
}
.harness-update-dialog::backdrop {
  background: #172c4538;
}
header,
footer {
  padding: 13px 18px;
}
header {
  border-bottom: 1px solid var(--line);
}
h2 {
  margin: 0;
  font-size: 15px;
  font-weight: 600;
}
.body {
  padding: 4px 18px;
  overflow-wrap: anywhere;
}
ul {
  list-style: none;
  padding: 0;
}
li {
  display: grid;
  gap: 3px;
  padding: 8px 0;
  border-bottom: 1px solid var(--line);
}
li span {
  color: var(--muted);
  font-size: 12px;
}
.warning {
  padding: 8px 10px;
  border-radius: 5px;
  color: #92530b;
  background: #fff2d8;
}
.success {
  color: #156844;
}
footer {
  display: flex;
  justify-content: flex-end;
  flex-wrap: wrap;
  gap: 6px;
}
button {
  appearance: none;
  font: inherit;
  font-size: 12px;
  padding: 5px 10px;
  border: 1px solid #cfd8e3;
  border-radius: 5px;
  background: white;
  color: var(--text);
  cursor: pointer;
  outline: none;
}
button:enabled:hover {
  background: #f1f5fa;
}
button:focus-visible {
  outline: 1.5px solid var(--accent);
  outline-offset: 1px;
}
button.primary {
  background: var(--accent);
  border-color: var(--accent);
  color: white;
}
button.primary:enabled:hover {
  background: #173f6b;
}
button:disabled {
  opacity: 0.5;
  cursor: default;
}
</style>
