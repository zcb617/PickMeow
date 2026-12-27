<script setup lang="ts">
import { ref, watch } from 'vue';
import ScheduleSettings from './ScheduleSettings.vue';
import {
  collectionSettings,
  saveCollectionSettings,
  testBrowser,
  type CollectionSettings,
} from '../api/browser';

const props = defineProps<{ active: boolean }>();
const emit = defineEmits<{ saved: [] }>();
const scopeLabels = { Articles: '长文', post: '短文' } as const;
const saved = ref<CollectionSettings>();
const draft = ref<CollectionSettings>();
const pending = ref<'load' | 'test' | 'save' | null>(null);
const editing = ref(false);
const scheduleKey = ref(0);
const error = ref('');
const version = ref('');
const feedback = ref('');

function cloneSettings(data: CollectionSettings): CollectionSettings {
  return {
    settings: { ...data.settings },
    plan: {
      ...data.plan,
      times: [...data.plan.times],
      scope: [...data.plan.scope],
      post: { ...data.plan.post },
    },
  };
}

function clearResult() {
  error.value = '';
  version.value = '';
  feedback.value = '';
}

function discard() {
  if (!saved.value || pending.value === 'save') return;
  draft.value = cloneSettings(saved.value);
  editing.value = false;
  scheduleKey.value += 1;
  clearResult();
}

let loadVersion = 0;
async function load() {
  const token = ++loadVersion;
  pending.value = 'load';
  editing.value = false;
  scheduleKey.value += 1;
  clearResult();
  try {
    const data = await collectionSettings();
    if (token !== loadVersion) return;
    saved.value = cloneSettings(data);
    draft.value = cloneSettings(data);
  } catch (e) {
    if (token !== loadVersion) return;
    saved.value = undefined;
    draft.value = undefined;
    error.value = `无法读取采集配置：${e}`;
  } finally {
    if (token === loadVersion) pending.value = null;
  }
}

watch(
  () => props.active,
  active => {
    if (active) void load();
  },
  { immediate: true },
);

async function run(action: 'save' | 'test') {
  if (!draft.value || pending.value) return;
  if (action === 'save' && editing.value) {
    error.value = '请先确认或取消正在编辑的时间。';
    return;
  }
  pending.value = action;
  clearResult();
  try {
    if (action === 'test') {
      version.value = await testBrowser(draft.value.settings);
    } else {
      await saveCollectionSettings(draft.value);
      saved.value = cloneSettings(draft.value);
      feedback.value = '配置已保存并生效';
      emit('saved');
    }
  } catch (e) {
    error.value = String(e);
  } finally {
    pending.value = null;
  }
}
</script>

<template>
  <form class="settings-panel" @submit.prevent="run('save')">
    <div class="scroll">
      <div v-if="draft">
        <fieldset :disabled="!!pending" @input="clearResult" @change="clearResult">
          <div class="row">
            <h2>浏览器连接</h2>
            <button type="button" @click="run('test')">测试连接</button>
          </div>
          <div class="profile" :class="{ active: draft.settings.active === 'local' }">
            <label
              ><input
                v-model="draft.settings.active"
                type="radio"
                name="browser"
                value="local"
              />日常浏览器</label
            >
            <input
              v-model.trim="draft.settings.localUrl"
              aria-label="日常浏览器 CDP 地址"
              placeholder="http://127.0.0.1:9222"
              spellcheck="false"
              autocomplete="off"
              @input="draft.settings.active = 'local'"
            />
          </div>
          <div class="profile" :class="{ active: draft.settings.active === 'docker' }">
            <label
              ><input
                v-model="draft.settings.active"
                type="radio"
                name="browser"
                value="docker"
              />Docker 浏览器</label
            >
            <input
              v-model.trim="draft.settings.dockerUrl"
              aria-label="Docker 浏览器 CDP 地址"
              placeholder="http://127.0.0.1:9223"
              spellcheck="false"
              autocomplete="off"
              @input="draft.settings.active = 'docker'"
            />
          </div>
          <p aria-live="polite">
            <span v-if="version" class="success"
              >{{ draft.settings.active === 'docker' ? 'Docker' : '日常' }} 浏览器 CDP 可用 ·
              {{ version }}</span
            >
            <span v-else-if="pending === 'test'"
              >正在检查 CDP 服务…{{
                draft.settings.active === 'local' ? ' 如 Chrome 提示授权，请在浏览器中确认。' : ''
              }}</span
            >
            <span v-else>两套地址分别保留，仅支持本机回环 HTTP 地址。测试连接不检查 X 登录。</span>
          </p>
        </fieldset>
        <section class="source" aria-labelledby="x-heading">
          <h2 id="x-heading">推特采集</h2>
          <fieldset class="scope" aria-label="采集范围" :disabled="!!pending" @change="clearResult">
            <h3>采集范围</h3>
            <label v-for="(label, key) in scopeLabels" :key="key">
              <input
                v-model="draft.plan.scope"
                class="choice-control"
                type="checkbox"
                :value="key"
                :disabled="draft.plan.scope.length === 1 && draft.plan.scope[0] === key"
              />
              {{ label }}
            </label>
            <span>至少选一项。未勾选的类型不执行，定时设置会保留。</span>
          </fieldset>
          <ScheduleSettings
            :key="scheduleKey"
            v-model="draft.plan"
            :disabled="!!pending"
            @update:model-value="clearResult"
            @editing="
              editing = $event;
              error = '';
              feedback = '';
            "
          />
          <p class="hint">最小化时照常采集。退出期间错过多次，启动后每类只补采一轮。</p>
        </section>
      </div>
      <div v-else-if="!pending" class="reload">
        <button type="button" @click="load">重新加载</button>
      </div>
    </div>
    <footer>
      <div v-if="error" role="alert" class="warn">{{ error }}</div>
      <div v-else role="status" class="feedback">{{ feedback }}</div>
      <button type="button" :disabled="pending === 'save' || !draft" @click="discard">
        放弃修改
      </button>
      <button type="submit" class="primary" :disabled="!!pending || !draft">保存配置</button>
    </footer>
  </form>
</template>

<style scoped>
button:disabled {
  cursor: not-allowed;
}
.settings-panel {
  flex: 1;
  display: flex;
  flex-direction: column;
  min-height: 0;
}
.scroll {
  flex: 1;
  overflow: auto;
  padding: 0 var(--page-gutter);
}
.reload {
  margin: 24px 0;
}
fieldset {
  margin: 0;
  padding: 23px 0;
  border: none;
  min-width: 0;
}
.row {
  display: flex;
  align-items: center;
  justify-content: space-between;
}
h2 {
  margin: 0;
  font-size: 15px;
  font-weight: 600;
  color: var(--text);
}
p {
  font-size: 12px;
  color: var(--muted);
  margin: 8px 0 0;
}
.profile {
  display: grid;
  grid-template-columns: 128px 1fr;
  align-items: center;
  gap: 8px;
  padding: 9px 12px;
  margin-top: 9px;
  border: 1px solid var(--line);
  border-radius: 5px;
}
.active {
  border-color: #86a7cb;
  background: #f5f9fe;
}
label {
  display: flex;
  align-items: center;
  gap: 7px;
  cursor: pointer;
}
input[type='radio'] {
  margin: 0;
  accent-color: var(--accent);
}
.profile > input {
  min-width: 0;
  font: inherit;
  color: var(--text);
  padding: 5px 10px;
  border: 1px solid #cfd8e3;
  border-radius: 5px;
}
input:focus-visible {
  outline: 1px solid var(--accent);
}
.source {
  border-top: 1px solid var(--line);
  padding: 20px 0;
}
.source h2 {
  margin-bottom: 4px;
}
.hint {
  padding-top: 12px;
  border-top: 1px solid var(--line);
}
.scope {
  display: flex;
  flex-wrap: wrap;
  gap: 8px 16px;
  align-items: center;
  padding: 14px 0;
  border-bottom: 1px solid var(--line);
}
.scope h3 {
  margin: 0;
  font-size: 14px;
  font-weight: 600;
}
.scope span {
  color: var(--muted);
  font-size: 12px;
}
.success {
  color: #176644;
}
footer {
  min-height: 56px;
  font-size: 12px;
}
footer div {
  flex: 1;
  overflow-wrap: anywhere;
}
footer button {
  flex-shrink: 0;
}
.feedback {
  color: #176644;
}
</style>
