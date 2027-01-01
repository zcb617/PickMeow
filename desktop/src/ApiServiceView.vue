<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue';
import SettingSwitch from './SettingSwitch.vue';
import HarnessSettings from './HarnessSettings.vue';
import {
  apiServiceState,
  saveApiService,
  type ApiServiceStatus,
  type ApiServiceStateDto,
  type HarnessOverviewDto,
  type SaveApiServiceRequest,
} from './api/service';
const props = defineProps<{ active: boolean }>();
const emit = defineEmits<{
  status: [ApiServiceStatus];
  harness: [HarnessOverviewDto | undefined];
}>();
const harness = ref<InstanceType<typeof HarnessSettings>>();
async function refreshHarness() {
  await harness.value?.refresh();
}
defineExpose({ refreshHarness });
const state = ref<ApiServiceStateDto>();
const draft = ref<SaveApiServiceRequest>();
const syncing = ref(false);
const dirty = computed(() => {
  const saved = state.value?.config;
  const current = draft.value;
  return (
    !saved ||
    !current ||
    current.enabled !== saved.enabled ||
    current.host !== saved.host ||
    current.port !== saved.port ||
    current.token !== saved.token
  );
});
const visible = ref(false),
  busy = ref(false),
  feedback = ref(''),
  warning = ref('');
function reset() {
  visible.value = false;
  feedback.value = '';
  warning.value = '';
  if (state.value) draft.value = { ...state.value.config };
}
function update(s: ApiServiceStateDto) {
  state.value = s;
  emit('status', s.status);
  reset();
}
async function load() {
  if (busy.value) return;
  busy.value = true;
  try {
    update(await apiServiceState());
  } catch {
    warning.value = '无法读取接口服务状态';
    emit('status', 'failed');
  } finally {
    busy.value = false;
  }
}
onMounted(load);
watch(
  () => props.active,
  active => {
    if (active) void load();
    else visible.value = false;
  },
);
const validation = computed(() => {
  const c = draft.value;
  if (!c) return '';
  if (!c.host.trim()) return '请输入监听 IP';
  if (!Number.isInteger(c.port) || c.port < 1024 || c.port > 65535)
    return '监听端口应为 1024 至 65535 的整数';
  const token = c.token.trim();
  if (/\s/.test(token) || [...token].length > 256 || (c.enabled && [...token].length < 16))
    return 'Token 不得包含空白，开启时需 16 至 256 位';
  return '';
});
watch(
  draft,
  () => {
    warning.value = '';
    feedback.value = '';
  },
  { deep: true, flush: 'sync' },
);
async function save() {
  if (!draft.value || busy.value || syncing.value || validation.value) return;
  busy.value = true;
  try {
    update(await saveApiService({ ...draft.value }));
    feedback.value = '配置已保存并生效';
  } catch (e) {
    warning.value = String(e);
    try {
      state.value = await apiServiceState();
      emit('status', state.value.status);
    } catch {
      emit('status', 'failed');
    }
  } finally {
    busy.value = false;
  }
}
function generate() {
  if (draft.value)
    draft.value.token = Array.from(crypto.getRandomValues(new Uint8Array(32)), v =>
      v.toString(16).padStart(2, '0'),
    ).join('');
}
const base = computed(() => {
  const host = draft.value?.host.trim() ?? '';
  return `http://${host.includes(':') ? `[${host}]` : host}:${draft.value?.port}`;
});
const endpoints = computed(() => [
  { name: 'REST API', url: base.value + '/api/v1' },
  { name: 'MCP 端点', url: base.value + '/mcp' },
]);
async function copy(value: string, name: string) {
  warning.value = '';
  feedback.value = '';
  try {
    await navigator.clipboard.writeText(value);
    feedback.value = `${name}已复制`;
  } catch {
    warning.value = '复制失败，请检查剪贴板权限';
  }
}
function copyConfig() {
  if (!draft.value) return;
  const token = draft.value.token.trim();
  if (!token || validation.value || [...token].length < 16) {
    feedback.value = '';
    warning.value = !token
      ? '请先填写访问 Token 或点击「随机生成」，再复制 MCP 配置。'
      : validation.value || '复制 MCP 配置需要至少 16 位的访问 Token。';
    return;
  }
  const url =
    base.value.replace('://0.0.0.0:', '://127.0.0.1:').replace('://[::]:', '://[::1]:') + '/mcp';
  void copy(
    JSON.stringify(
      {
        mcpServers: {
          'social-workspace': {
            type: 'http',
            url,
            headers: { Authorization: `Bearer ${token}` },
          },
        },
      },
      null,
      2,
    ),
    'MCP 配置（含 Token）',
  );
}
</script>
<template>
  <main class="service">
    <header>
      <strong>接口服务 <span>/ HTTP API · MCP</span></strong>
    </header>
    <div class="scroll">
      <fieldset v-if="draft" :disabled="busy">
        <section>
          <div class="row">
            <h2>随应用启动</h2>
            <SettingSwitch
              label="启用接口服务"
              :enabled="draft.enabled"
              @toggle="draft.enabled = !draft.enabled"
            />
            <span v-if="state" class="pill" :class="state.status">{{
              state.status === 'running'
                ? `运行中 · ${state.listeningAddr}`
                : state.status === 'failed'
                  ? '启动失败'
                  : '已停止'
            }}</span>
          </div>
          <p>开启后随桌面端启动，保存后立即生效。退出应用时停止服务。</p>
          <p v-if="state?.error" role="alert" class="alert">{{ state.error }}</p>
        </section>
        <section>
          <h2>监听地址与访问令牌</h2>
          <div class="address">
            <label
              >监听 IP<input v-model="draft.host" spellcheck="false" placeholder="0.0.0.0" /></label
            ><label
              >监听端口<input v-model.number="draft.port" type="number" min="1024" max="65535"
            /></label>
          </div>
          <label for="api-token">访问 Token</label>
          <div class="row">
            <input
              id="api-token"
              v-model="draft.token"
              :type="visible ? 'text' : 'password'"
              autocomplete="off"
              spellcheck="false"
              placeholder="开启时至少 16 位"
            /><button @click="visible = !visible">{{ visible ? '隐藏' : '显示' }}</button
            ><button @click="generate">随机生成</button
            ><button :disabled="!draft.token" @click="copy(draft.token.trim(), 'Token')">
              复制
            </button>
          </div>
          <p>
            请求头：<code>Authorization: Bearer &lt;Token&gt;</code>。HTTP
            不加密，仅在可信网络中使用。
          </p>
        </section>
        <section>
          <h2>接入地址</h2>
          <div class="urls">
            <div v-for="endpoint in endpoints" :key="endpoint.name" class="row">
              <b>{{ endpoint.name }}</b><code>{{ endpoint.url }}</code
              ><button
                :aria-label="`复制 ${endpoint.name}`"
                @click="copy(endpoint.url, endpoint.name)"
              >
                复制
              </button>
            </div>
          </div>
          <div class="row">
            <p>
              远程连接时，将 0.0.0.0 或 :: 换成本机实际 IP。复制的 MCP
              配置含令牌，默认使用本机地址。
            </p>
            <button @click="copyConfig">复制 MCP 配置</button>
          </div>
        </section>
        <section v-if="state">
          <HarnessSettings
            ref="harness"
            :saved="state"
            :active="active"
            :dirty="dirty"
            @overview="emit('harness', $event)"
            @syncing="syncing = $event"
          />
        </section>
      </fieldset>
      <button v-else-if="!busy" @click="load">重新加载</button>
    </div>
    <footer>
      <div role="status" :class="{ warn: warning || validation }">
        {{ warning || validation || feedback }}
      </div>
      <button :disabled="busy || !draft" @click="reset">放弃修改</button
      ><button class="primary" :disabled="busy || syncing || !draft || !!validation" @click="save">
        保存配置
      </button>
    </footer>
  </main>
</template>
<style scoped>
button:disabled {
  cursor: not-allowed;
}
.pill {
  margin-left: auto;
  border-radius: 18px;
  padding: 3px 11px;
  font-size: 12px;
  background: #edf1f6;
  color: var(--muted);
}
.running {
  background: #e4f6ed;
  color: #156844;
}
.failed,
.alert {
  color: #92530b;
  background: #fff2d8;
}
.alert {
  padding: 9px 12px;
  border-radius: 5px;
}
.scroll {
  flex: 1;
  overflow: auto;
  padding: 0 var(--page-gutter);
}
fieldset {
  margin: 0;
  padding: 0;
  min-width: 0;
  border: none;
}
section {
  padding: 23px 0;
}
section + section {
  border-top: 1px solid var(--line);
}
h2 {
  margin: 0;
  font-size: 15px;
  font-weight: 600;
}
section > h2 {
  margin-bottom: 15px;
}
.row {
  display: flex;
  gap: 10px;
  align-items: center;
}
.row button {
  white-space: nowrap;
}
.row h2 {
  margin-right: 5px;
}
p {
  margin: 8px 0 0;
  color: var(--muted);
  font-size: 12px;
  flex: 1;
}
.address {
  display: grid;
  grid-template-columns: minmax(0, 2fr) minmax(110px, 1fr);
  gap: 16px;
  margin-bottom: 14px;
}
label {
  display: block;
  font-size: 12px;
}
section > label {
  margin-bottom: 5px;
}
label input {
  margin-top: 5px;
  width: 100%;
}
input {
  flex: 1;
  min-width: 0;
  border: 1px solid #cfd8e3;
  border-radius: 5px;
  font: inherit;
  color: inherit;
  padding: 6px 10px;
}
input:focus {
  outline: 1px solid var(--accent);
}
.urls {
  padding: 10px 15px;
  background: #f0f6ff;
  border-radius: 7px;
  color: var(--accent);
  margin-bottom: 10px;
}
.urls b {
  width: 78px;
  font-size: 12px;
}
.urls code {
  flex: 1;
  overflow-wrap: anywhere;
}
.urls .row + .row {
  margin-top: 9px;
}
.urls button {
  border: none;
  background: none;
  color: var(--accent);
}
footer {
  min-height: 56px;
  font-size: 12px;
}
footer div {
  flex: 1;
}
</style>
