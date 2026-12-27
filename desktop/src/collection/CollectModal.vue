<script setup lang="ts">
import { computed, nextTick, ref } from 'vue';
import { collectionAccounts, type Account } from '../api/browser';
import type { CollectionKind, CollectRequest } from '../api/collection';
import SelectBox from '../SelectBox.vue';

export type CollectMode = 'authors' | 'link';
export type CollectSelection = { request: CollectRequest; name?: string };
const props = defineProps<{ articlesBusy: boolean; postsBusy: boolean }>();
const emit = defineEmits<{ submit: [selection: CollectSelection] }>();

const dialog = ref<HTMLDialogElement>();
const authorTab = ref<HTMLButtonElement>();
const linkTab = ref<HTMLButtonElement>();
const searchInput = ref<HTMLInputElement>();
const mode = ref<CollectMode>('authors');
const content = ref<CollectionKind[]>(['Articles']);
const platformOptions = [{ value: 'x', label: 'X' }];
const platform = ref('x');
const durationLabels = { articleMinutes: '长文采集时间', postMinutes: '短文采集时间' };
const durationUnits = [
  { value: 'days', label: '天', minutes: 24 * 60 },
  { value: 'hours', label: '小时', minutes: 60 },
  { value: 'minutes', label: '分钟', minutes: 1 },
];
const maxDurationMinutes = 0xffff_ffff;
const durationInputs = ref(defaultDurations());
const authorScope = ref<'all' | 'specified'>('all');
const accounts = ref<Account[]>([]);
const loading = ref(false);
const error = ref('');
const query = ref('');
const selectedHandles = ref<string[]>([]);
const url = ref('');

type DurationInput = { value: number | string; unit: string };
function defaultDurations(): Record<keyof typeof durationLabels, DurationInput> {
  return {
    articleMinutes: { value: 1, unit: 'hours' },
    postMinutes: { value: 1, unit: 'hours' },
  };
}

function toMinutes({ value, unit }: DurationInput): number | undefined {
  const multiplier = durationUnits.find(option => option.value === unit)?.minutes;
  if (typeof value !== 'number' || !Number.isSafeInteger(value) || value < 1 || !multiplier) {
    return undefined;
  }
  const minutes = value * multiplier;
  return minutes <= maxDurationMinutes ? minutes : undefined;
}

function matchesPinyin(syllables: string[], term: string) {
  if (!/^[a-z]{2,}$/.test(term)) return false;
  let remaining = new Set([term]);
  for (const syllable of syllables) {
    const next = new Set([term]);
    for (const rest of remaining) {
      if (syllable.startsWith(rest)) return true;
      if (rest.startsWith(syllable)) next.add(rest.slice(syllable.length));
      if (rest[0] === syllable[0]) next.add(rest.slice(1));
    }
    remaining = next;
  }
  return false;
}

const filteredAccounts = computed(() => {
  const terms = query.value.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (!terms.length) return accounts.value;
  return accounts.value.filter(a => {
    const text = `${a.name} @${a.handle}`.toLowerCase();
    return terms.every(term => text.includes(term) || matchesPinyin(a.syllables, term));
  });
});

const busyContent = computed(() => {
  const busy: string[] = [];
  if (props.articlesBusy && content.value.includes('Articles')) busy.push('长文');
  if (props.postsBusy && content.value.includes('post')) busy.push('短文');
  return busy.join('、');
});

const articleMinutes = computed(() =>
  content.value.includes('Articles') ? toMinutes(durationInputs.value.articleMinutes) : null,
);
const postMinutes = computed(() =>
  content.value.includes('post') ? toMinutes(durationInputs.value.postMinutes) : null,
);
const invalidDuration = computed(
  () => articleMinutes.value === undefined || postMinutes.value === undefined,
);

const canSubmit = computed(() => {
  if (mode.value === 'link') return url.value.trim().length > 0;
  if (loading.value || platform.value !== 'x' || !content.value.length || invalidDuration.value)
    return false;
  return authorScope.value === 'all' ? !!accounts.value.length : !!selectedHandles.value.length;
});

function switchMode(next: CollectMode) {
  mode.value = next;
  (next === 'authors' ? authorTab : linkTab).value?.focus();
}

function moveTab(event: KeyboardEvent) {
  if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
  event.preventDefault();
  switchMode(
    event.key === 'Home' || (event.key !== 'End' && mode.value === 'link') ? 'authors' : 'link',
  );
}

let requestToken = 0;
async function open(options?: { mode?: CollectMode; handle?: string }) {
  const token = ++requestToken;
  const preselectedHandle = options?.handle?.toLowerCase();
  loading.value = true;
  error.value = '';
  content.value = ['Articles'];
  durationInputs.value = defaultDurations();
  platform.value = 'x';
  authorScope.value = preselectedHandle ? 'specified' : 'all';
  query.value = '';
  url.value = '';
  accounts.value = [];
  mode.value = options?.mode ?? 'authors';
  selectedHandles.value = [];
  dialog.value?.showModal();
  try {
    const roster = await collectionAccounts();
    if (token !== requestToken || !dialog.value?.open) return;
    accounts.value = roster;
    if (preselectedHandle) {
      const account = roster.find(a => a.handle.toLowerCase() === preselectedHandle);
      if (account) selectedHandles.value = [account.handle];
      else error.value = '该账号已不在可采集名单中，请先在关注管理中启用。';
    }
  } catch (e) {
    if (token === requestToken) error.value = String(e);
  } finally {
    if (token === requestToken) {
      loading.value = false;
      if (preselectedHandle && mode.value === 'authors')
        void nextTick(() => searchInput.value?.focus());
    }
  }
}

function close() {
  dialog.value?.close();
}

function submit() {
  if (!canSubmit.value) return;
  close();
  if (mode.value === 'link') {
    emit('submit', { request: { mode: 'link', url: url.value.trim() } });
    return;
  }
  if (platform.value !== 'x') return;
  const handles = authorScope.value === 'specified' ? [...selectedHandles.value] : null;
  const single = handles?.length === 1 ? handles[0] : undefined;
  emit('submit', {
    request: {
      mode: 'authors',
      platform: platform.value,
      content: [...content.value],
      articleMinutes: articleMinutes.value,
      postMinutes: postMinutes.value,
      author: single ?? handles,
    },
    name: accounts.value.find(a => a.handle === single)?.name,
  });
}

defineExpose({ open });
</script>

<template>
  <dialog ref="dialog" class="collect-dialog" aria-labelledby="collect-modal-title">
    <form @submit.prevent="submit">
      <div class="head">
        <h2 id="collect-modal-title">发起采集</h2>
        <button type="button" class="close-btn" aria-label="关闭窗口" @click="close">×</button>
      </div>
      <div class="body">
        <div class="modes" role="tablist" aria-label="采集方式" @keydown="moveTab">
          <button
            id="collect-authors-tab"
            ref="authorTab"
            type="button"
            role="tab"
            aria-controls="collect-authors-panel"
            :aria-selected="mode === 'authors'"
            :tabindex="mode === 'authors' ? 0 : -1"
            @click="switchMode('authors')"
          >
            按作者采集
          </button>
          <button
            id="collect-link-tab"
            ref="linkTab"
            type="button"
            role="tab"
            aria-controls="collect-link-panel"
            :aria-selected="mode === 'link'"
            :tabindex="mode === 'link' ? 0 : -1"
            @click="switchMode('link')"
          >
            粘贴链接
          </button>
        </div>

        <div
          v-if="mode === 'authors'"
          id="collect-authors-panel"
          class="panel"
          role="tabpanel"
          aria-labelledby="collect-authors-tab"
        >
          <div class="choice">
            <strong>平台</strong>
            <SelectBox
              v-model="platform"
              label="平台"
              :options="platformOptions"
              class="platform-select"
            />
          </div>
          <div v-for="(label, key) in durationLabels" :key="key" class="choice">
            <strong>{{ label }}</strong>
            <input
              v-model.number="durationInputs[key].value"
              class="field duration-field"
              type="number"
              min="1"
              step="1"
              :aria-label="label"
            />
            <SelectBox
              v-model="durationInputs[key].unit"
              :label="`${label}单位`"
              :options="durationUnits"
              class="duration-select"
            />
          </div>
          <p v-if="invalidDuration" class="warn" role="alert">
            所选内容的采集时长须为有效范围内的正整数。
          </p>
          <div class="choice" role="group" aria-label="内容">
            <strong>内容</strong>
            <label
              ><input
                v-model="content"
                class="choice-control"
                type="checkbox"
                value="Articles"
              />长文</label
            >
            <label
              ><input
                v-model="content"
                class="choice-control"
                type="checkbox"
                value="post"
              />短文</label
            >
          </div>
          <div class="choice" role="radiogroup" aria-label="作者">
            <strong>作者</strong>
            <label
              ><input
                v-model="authorScope"
                class="choice-control"
                type="radio"
                value="all"
                name="author-scope"
              />全部已启用</label
            >
            <label
              ><input
                v-model="authorScope"
                class="choice-control"
                type="radio"
                value="specified"
                name="author-scope"
              />手动指定</label
            >
            <span v-if="authorScope === 'specified'" class="selected-count" role="status">
              已选 {{ selectedHandles.length }} 位
            </span>
          </div>
          <template v-if="authorScope === 'specified'">
            <input
              ref="searchInput"
              v-model="query"
              type="search"
              class="field"
              aria-label="搜索关注名单中的作者"
              :placeholder="`搜索昵称、拼音或 @账号（${accounts.length} 位）`"
              autocomplete="off"
              spellcheck="false"
              :disabled="loading"
            />
            <div class="author-list" role="group" aria-label="关注名单">
              <label
                v-for="a in filteredAccounts"
                :key="a.handle"
                class="author-item"
                :class="{ selected: selectedHandles.includes(a.handle) }"
              >
                <input
                  v-model="selectedHandles"
                  class="choice-control"
                  type="checkbox"
                  :value="a.handle"
                />
                <span class="author-name"
                  >{{ a.name }} <small>@{{ a.handle }}</small></span
                >
              </label>
              <p v-if="!filteredAccounts.length && !loading" class="empty-list">
                {{ accounts.length ? '没有匹配的作者' : '暂无已启用的 X 作者' }}
              </p>
            </div>
          </template>
          <p v-else-if="loading">正在读取关注名单…</p>
          <p v-else-if="accounts.length">共 {{ accounts.length }} 位已启用的 X 作者。</p>
          <p v-else>暂无已启用的 X 作者，请先在「关注管理」中添加并启用。</p>
          <p class="tip">从现在往前采集所选时长内的内容，不影响定时采集进度。</p>
          <p v-if="busyContent" class="tip" role="status">
            {{ busyContent }}任务正在运行；提交时分别检查，未被占用的类型仍可采集。
          </p>
          <p v-if="error" role="alert" class="warn">{{ error }}</p>
        </div>

        <div
          v-else
          id="collect-link-panel"
          class="panel"
          role="tabpanel"
          aria-labelledby="collect-link-tab"
        >
          <input
            v-model.trim="url"
            type="url"
            class="field"
            aria-label="原帖链接"
            placeholder="https://x.com/账号/status/帖子ID"
            autocomplete="off"
            spellcheck="false"
            required
          />
          <p class="tip">自动识别平台和长文、短文，目前仅支持已启用作者的 X 原帖链接。</p>
        </div>
      </div>
      <div class="foot">
        <button type="button" @click="close">取消</button>
        <button
          type="submit"
          class="primary"
          :formnovalidate="mode === 'authors'"
          :disabled="!canSubmit"
        >
          开始采集
        </button>
      </div>
    </form>
  </dialog>
</template>

<style scoped>
.platform-select {
  flex: 0 0 96px;
}
.collect-dialog {
  width: min(510px, 94vw);
  height: min(620px, 90vh);
  overflow: hidden;
  margin: auto;
  padding: 0;
  border: 1px solid var(--line);
  border-radius: 8px;
  color: var(--text);
  box-shadow: 0 16px 48px #172c4530;
}
.collect-dialog::backdrop {
  background: #172c4538;
}
.collect-dialog form {
  display: flex;
  flex-direction: column;
  height: 100%;
}
.head {
  flex: none;
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 13px 18px;
  border-bottom: 1px solid var(--line);
}
h2 {
  margin: 0;
  font-size: 15px;
  font-weight: 600;
}
.close-btn {
  border: 0;
  background: transparent;
  color: var(--muted);
  font-size: 18px;
  line-height: 1;
  padding: 2px 6px;
}
.body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 16px 18px;
}
.modes {
  display: flex;
  gap: 16px;
  margin-bottom: 14px;
  border-bottom: 1px solid var(--line);
}
.modes button {
  padding: 6px 0 8px;
  border: 0;
  border-radius: 0;
  background: transparent;
  color: var(--muted);
}
.modes button[aria-selected='true'] {
  color: var(--accent);
  box-shadow: inset 0 -2px var(--accent);
  font-weight: 600;
}
.panel {
  padding: 12px;
  border-radius: 6px;
  background: #f7f9fc;
  border: 1px solid #e3eaf2;
  font-size: 12px;
}
.choice {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  margin-bottom: 10px;
}
.choice > strong {
  min-width: 2em;
}
.choice label {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  cursor: pointer;
}
.panel p {
  margin: 0;
  color: var(--muted);
}
.field {
  display: block;
  width: 100%;
  height: 32px;
  padding: 0 10px;
  border: 1px solid #cfd8e3;
  border-radius: 4px;
  font: inherit;
  font-size: 12px;
  color: var(--text);
  background: white;
}
.duration-field {
  width: 90px;
}
.duration-select {
  flex: 0 0 82px;
}
.selected-count {
  color: var(--accent);
}
.author-list {
  margin-top: 8px;
  height: 150px;
  overflow-y: auto;
  border: 1px solid var(--line);
  border-radius: 5px;
  background: white;
  padding: 3px;
}
.author-item {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  padding: 6px 8px;
  border: 0;
  border-radius: 4px;
  background: transparent;
  cursor: pointer;
  font-size: 12px;
}
.author-item:hover {
  background: #f1f6fc;
}
.author-item.selected {
  background: var(--selected);
  color: var(--accent);
  font-weight: 600;
}
.author-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.author-item small {
  background: none;
  padding: 0;
  margin: 0;
  color: var(--muted);
  font-weight: 400;
}
.empty-list {
  padding: 12px;
  text-align: center;
  color: var(--muted);
}
.tip {
  margin-top: 8px !important;
}
.warn {
  margin: 10px 0 0;
  font-size: 12px;
}
.foot {
  flex: none;
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  padding: 12px 18px;
  border-top: 1px solid var(--line);
  background: #f9fbfd;
}
.foot button {
  height: 30px;
}
</style>
