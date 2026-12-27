<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from 'vue';
import {
  editFollow,
  follow,
  listFollows,
  openProfile,
  parseProfile,
  setCollectionEnabled,
  unfollow,
  type Follow,
  type Platform,
  type Profile,
} from '../api/accounts';

import SelectBox from '../SelectBox.vue';

const props = defineProps<{ active: boolean }>();
const emit = defineEmits<{
  collect: [handle: string];
  view: [handle: string];
  count: [label: string];
}>();
const rosterEl = ref<HTMLElement>();
const editor = ref<HTMLDialogElement>();
const rows = ref<Follow[]>([]);
const loading = ref(false);
const busy = ref(false);
const error = ref('');
const formError = ref('');
const query = ref('');
const platform = ref<Platform | 'all'>('all');
const status = ref('');
const statusOptions = [
  { value: '', label: '全部状态' },
  { value: '已启用', label: '已启用' },
  { value: '已暂停', label: '已暂停' },
  { value: '待接入', label: '待接入' },
];
const labels = { all: '全部', x: 'X', youtube: 'YouTube' };
const tabs = ['all', 'x', 'youtube'] as const;
const count = (key: typeof platform.value) =>
  key === 'all' ? rows.value.length : rows.value.filter(a => a.platform === key).length;
const state = (a: Follow) =>
  a.platform === 'youtube' ? '待接入' : a.enabled ? '已启用' : '已暂停';
const visible = computed(() => {
  const terms = query.value.toLowerCase().trim().split(/\s+/);
  return rows.value.filter(a => {
    if (platform.value !== 'all' && platform.value !== a.platform) return false;
    if (status.value && status.value !== state(a)) return false;
    const text = `${a.name} @${a.handle} ${a.notes}`.toLowerCase();
    return terms.every(term => text.includes(term));
  });
});
const countLabel = computed(() => (loading.value || error.value ? '—' : String(rows.value.length)));
watch(countLabel, label => emit('count', label), { immediate: true });

async function reload() {
  loading.value = true;
  error.value = '';
  try {
    rows.value = await listFollows();
  } catch (e) {
    rows.value = [];
    error.value = `无法加载关注名单：${e}`;
  } finally {
    loading.value = false;
  }
}
onMounted(reload);
watch(
  () => props.active,
  active => {
    if (active && !loading.value) void reload();
  },
);
const action = ref<'add' | 'edit' | 'remove'>('add');
const current = ref<Follow>();
const url = ref('');
const name = ref('');
const notes = ref('');
const preview = ref<Profile>();
const parseError = ref('');
watch(url, (value, _, cleanup) => {
  preview.value = undefined;
  parseError.value = '';
  if (!value) return;
  let stale = false;
  const timer = setTimeout(async () => {
    try {
      const parsed = await parseProfile(value);
      if (!stale) preview.value = parsed;
    } catch (e) {
      if (!stale) parseError.value = String(e);
    }
  }, 180);
  cleanup(() => {
    stale = true;
    clearTimeout(timer);
  });
});

async function showForm(mode: typeof action.value, account?: Follow) {
  formError.value = '';
  current.value = account;
  action.value = mode;
  url.value = '';
  name.value = account?.name ?? '';
  notes.value = account?.notes ?? '';
  await nextTick();
  editor.value?.showModal();
}

async function save() {
  if (busy.value) return;
  formError.value = '';
  busy.value = true;
  try {
    const account = current.value;
    let added: number | undefined;
    if (!account) {
      added = await follow(url.value, name.value, notes.value);
      platform.value = 'all';
      status.value = query.value = '';
    } else if (action.value === 'remove') await unfollow(account.id);
    else await editFollow(account.id, name.value, notes.value);
    editor.value?.close();
    await reload();
    if (added !== undefined) {
      await nextTick();
      rosterEl.value
        ?.querySelector(`[data-account="${added}"]`)
        ?.scrollIntoView({ block: 'nearest' });
    }
  } catch (e) {
    formError.value = String(e);
  } finally {
    busy.value = false;
  }
}

async function perform(account: Follow, operation: 'open' | 'toggle') {
  if (busy.value) return;
  busy.value = true;
  error.value = '';
  try {
    if (operation === 'open') await openProfile(account.id);
    else {
      await setCollectionEnabled(account.id, !account.enabled);
      await reload();
    }
  } catch (e) {
    error.value = String(e);
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <main class="follows">
    <header>
      <strong>关注管理 <span>/ 本地关注名单</span></strong>
    </header>
    <div class="bar tools">
      <button
        v-for="tab in tabs"
        :key="tab"
        :aria-pressed="platform === tab"
        @click="platform = tab"
      >
        {{ labels[tab] }} {{ count(tab) }}
      </button>
      <input
        v-model="query"
        type="search"
        aria-label="搜索关注名单"
        placeholder="搜索昵称、@账号、备注"
      />
      <SelectBox v-model="status" label="采集状态" :options="statusOptions" align="right" />
      <button class="primary" :disabled="busy || loading" @click="showForm('add')">
        ＋ 添加关注
      </button>
    </div>
    <div v-if="error" role="alert" class="warn error-bar">
      {{ error }} <button @click="reload">重试</button>
    </div>
    <div ref="rosterEl" class="roster table-pane">
      <table>
        <thead>
          <tr>
            <th>平台</th>
            <th>作者 / 主页</th>
            <th>备注</th>
            <th>采集状态</th>
            <th>操作</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="a in visible" :key="a.id" :data-account="a.id">
            <td>{{ labels[a.platform] }}</td>
            <td>
              <button
                class="link"
                :title="`打开主页：${a.url}`"
                :disabled="busy"
                @click="perform(a, 'open')"
              >
                {{ a.name }}<span>@{{ a.handle }} ↗</span>
              </button>
            </td>
            <td :title="a.notes">{{ a.notes || '—' }}</td>
            <td>
              <span :class="{ active: a.enabled }">{{ state(a) }}</span>
            </td>
            <td>
              <template v-if="a.platform === 'x'">
                <button :disabled="busy" @click="emit('view', a.handle)">文章</button>
                <button v-if="a.enabled" :disabled="busy" @click="emit('collect', a.handle)">
                  采集
                </button>
                <button :disabled="busy" @click="perform(a, 'toggle')">
                  {{ a.enabled ? '暂停' : '恢复' }}
                </button>
              </template>
              <button :disabled="busy" @click="showForm('edit', a)">编辑</button>
              <button :disabled="busy" @click="showForm('remove', a)">取消关注</button>
            </td>
          </tr>
        </tbody>
      </table>
      <p v-if="!visible.length && !error" role="status">
        {{ loading ? '正在加载…' : rows.length ? '没有匹配的关注账号' : '还没有关注账号' }}
      </p>
    </div>
    <footer>
      共 {{ visible.length }} 个账号 · 仅管理本地名单，不改变平台上的关注关系。YouTube
      暂不支持采集。
    </footer>
    <dialog
      ref="editor"
      class="editor"
      aria-labelledby="edit-title"
      @cancel="busy && $event.preventDefault()"
    >
      <form @submit.prevent="save">
        <h2 id="edit-title">
          {{ action === 'add' ? '添加关注' : action === 'edit' ? '编辑关注' : '取消关注' }}
        </h2>
        <p v-if="current">
          {{ labels[current.platform] }} · {{ current.name }} @{{ current.handle }}
        </p>
        <p v-if="action === 'remove'">
          从本地关注名单移除该账号？已采集的文章、收藏和同步进度会保留。
        </p>
        <template v-else>
          <label v-if="!current"
            >主页链接
            <input
              v-model.trim="url"
              type="url"
              required
              placeholder="https://x.com/账号 或 https://www.youtube.com/@频道"
            />
            <span v-if="preview" class="active"
              >{{ labels[preview.platform] }} · @{{ preview.handle }}</span
            >
            <span v-else-if="parseError" class="warn">{{ parseError }}</span>
          </label>
          <label
            >昵称<input
              v-model="name"
              maxlength="80"
              :required="!!current"
              placeholder="留空使用账号名"
          /></label>
          <label>备注<textarea v-model="notes" maxlength="500" rows="3" /></label>
        </template>
        <p v-if="formError" role="alert" class="warn">{{ formError }}</p>
        <div class="bar actions">
          <button type="button" :disabled="busy" @click="editor?.close()">取消</button>
          <button :class="action === 'remove' ? 'danger' : 'primary'" :disabled="busy">
            {{ action === 'remove' ? '确认取消关注' : '保存' }}
          </button>
        </div>
      </form>
    </dialog>
  </main>
</template>

<style scoped>
dialog {
  color: var(--text);
  border: 1px solid var(--line);
  border-radius: 8px;
  padding: 0;
  box-shadow: 0 16px 52px #172c4520;
}
dialog::backdrop {
  background: #172c4538;
}
.bar {
  display: flex;
  gap: 8px;
  align-items: center;
  flex-wrap: wrap;
  padding: 10px var(--page-gutter);
}
h2 {
  font-size: 16px;
  margin: 0 auto 0 0;
  color: var(--text);
  font-weight: 600;
}
.tools {
  border-bottom: 1px solid var(--line);
}
.tools > button {
  height: 30px;
}
.tools > button:not(.primary) {
  border-color: transparent;
}
.tools > button[aria-pressed='true'] {
  background: var(--selected);
  color: var(--accent);
  font-weight: 600;
}
input,
textarea {
  padding: 6px 9px;
  font: inherit;
  color: inherit;
  border: 1px solid #cfd8e3;
  border-radius: 4px;
}
.tools input {
  margin-left: auto;
  width: 230px;
  height: 30px;
  padding: 0 10px;
  font-size: 12px;
}
.roster {
  overflow: auto;
  flex: 1;
}
table {
  min-width: 768px;
}
th:first-child {
  width: 86px;
}
th:nth-child(2) {
  width: 24%;
}
th:nth-child(3) {
  width: auto;
}
th:nth-child(4) {
  width: 78px;
}
th:last-child {
  width: 325px;
}
tbody tr {
  cursor: auto;
}
td button {
  margin-left: 4px;
  padding: 4px 7px;
}
.link {
  display: block;
  text-align: left;
  width: 100%;
  margin: 0;
  padding: 0;
  color: var(--accent);
  background: transparent;
  border: none;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 13px;
}
.link:hover {
  text-decoration: underline;
}
.link span {
  display: block;
  color: var(--muted);
  font-size: 11px;
  overflow: hidden;
  text-overflow: ellipsis;
}
.active {
  color: #147450;
}
.error-bar,
.roster p {
  padding: 10px var(--page-gutter);
  font-size: 12px;
}
.roster p {
  color: var(--muted);
}
.editor {
  width: 440px;
  padding: 20px;
}
.editor label {
  display: grid;
  gap: 4px;
  margin-top: 14px;
}
.editor p {
  overflow-wrap: anywhere;
}
textarea {
  resize: vertical;
}
.actions {
  justify-content: end;
  padding: 18px 0 0;
}
.danger {
  color: #ad3526;
  border-color: #dba89d;
}
</style>
