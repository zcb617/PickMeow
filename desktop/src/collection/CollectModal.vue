<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue';
import { collectionAccounts, type Account } from '../api/browser';
import { listFollows, type Platform } from '../api/accounts';
import type { CollectionKind, CollectRequest } from '../api/collection';
import SelectBox from '../SelectBox.vue';
import { isExplicitUnsupportedYoutubeLink } from './youtubeView';

export type CollectMode = 'authors' | 'link';
export type CollectSelection = { request: CollectRequest; name?: string };
export type CollectOptions = { mode?: CollectMode } & (
  | { platform?: 'x'; handle?: string }
  | { platform: 'youtube'; accountId?: number }
  | { platform: 'bilibili'; accountId?: number }
);
const props = defineProps<{
  articlesBusy: boolean;
  postsBusy: boolean;
  youtubeBusy: boolean;
  bilibiliBusy?: boolean;
}>();
const emit = defineEmits<{ submit: [selection: CollectSelection] }>();

const dialog = ref<HTMLDialogElement>();
const authorTab = ref<HTMLButtonElement>();
const linkTab = ref<HTMLButtonElement>();
const searchInput = ref<HTMLInputElement>();
const mode = ref<CollectMode>('authors');
const content = ref<CollectionKind[]>(['Articles']);
const platformOptions = [
  { value: 'x', label: 'X' },
  { value: 'youtube', label: 'YouTube' },
  { value: 'bilibili', label: 'B 站' },
];
const platform = ref<Platform>('x');
const youtube = computed(() => platform.value === 'youtube');
const bilibili = computed(() => platform.value === 'bilibili');
const videoPlatform = computed(() => youtube.value || bilibili.value);
const durationLabels = { articleMinutes: '长文采集时间', postMinutes: '短文采集时间' };
const videoDays = ref<number | string>(1);
const durationUnits = [
  { value: 'days', label: '天', minutes: 24 * 60 },
  { value: 'hours', label: '小时', minutes: 60 },
  { value: 'minutes', label: '分钟', minutes: 1 },
];
const maxU32 = 0xffff_ffff;
const durationInputs = ref(defaultDurations());
const authorScope = ref<'all' | 'specified'>('all');
type AuthorOption = Pick<Account, 'handle' | 'name' | 'syllables'> &
  (
    | { platform: 'x'; id: string }
    | { platform: 'youtube' | 'bilibili'; id: number; enabled: boolean }
  );
const accounts = ref<AuthorOption[]>([]);
const loading = ref(false);
const error = ref('');
const query = ref('');
const selectedIds = ref<AuthorOption['id'][]>([]);
const url = ref('');
const unsupportedLink = ref(false);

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
  return minutes <= maxU32 ? minutes : undefined;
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
const youtubeDays = computed(() => {
  const days = videoDays.value;
  return typeof days === 'number' && Number.isInteger(days) && days >= 1 && days <= maxU32
    ? days
    : undefined;
});
const invalidDuration = computed(() =>
  videoPlatform.value
    ? youtubeDays.value === undefined
    : articleMinutes.value === undefined || postMinutes.value === undefined,
);

const canSubmit = computed(() => {
  if (mode.value === 'link') return url.value.trim().length > 0;
  if (loading.value || invalidDuration.value || (!videoPlatform.value && !content.value.length))
    return false;
  return authorScope.value === 'all' ? !!accounts.value.length : !!selectedIds.value.length;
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
async function loadAccounts(source: Platform, preselected?: string | number) {
  const token = ++requestToken;
  loading.value = true;
  error.value = '';
  accounts.value = [];
  selectedIds.value = [];
  authorScope.value = preselected === undefined ? 'all' : 'specified';
  query.value = '';
  try {
    const roster: AuthorOption[] =
      source !== 'x'
        ? (await listFollows())
            .filter(a => a.platform === source)
            .map(a => ({
              platform: source,
              id: a.id,
              handle: a.handle,
              name: a.name,
              enabled: a.enabled,
              syllables: [],
            }))
        : (await collectionAccounts()).map(a => ({ ...a, platform: 'x', id: a.handle }));
    if (token !== requestToken || !dialog.value?.open) return;
    accounts.value = roster;
    if (source === 'bilibili' && preselected === undefined)
      selectedIds.value = roster.map(a => a.id);
    if (preselected !== undefined) {
      const account = roster.find(
        a => (a.platform === 'x' ? a.id.toLowerCase() : a.id) === preselected,
      );
      if (account) selectedIds.value = [account.id];
      else
        error.value =
          source === 'bilibili'
            ? '该 UP 主已不在关注名单中，请先在关注管理中添加。'
            : source === 'youtube'
              ? '该频道已不在关注名单中，请先在关注管理中添加。'
              : '该账号已不在可采集名单中，请先在关注管理中启用。';
    }
  } catch (e) {
    if (token === requestToken && dialog.value?.open) error.value = String(e);
  } finally {
    if (token === requestToken) {
      loading.value = false;
      if (preselected !== undefined && mode.value === 'authors' && dialog.value?.open)
        void nextTick(() => searchInput.value?.focus());
    }
  }
}

function changePlatform(value: string) {
  if ((value !== 'x' && value !== 'youtube' && value !== 'bilibili') || value === platform.value)
    return;
  platform.value = value;
  void loadAccounts(value);
  void nextTick(() =>
    dialog.value
      ?.querySelector<HTMLElement>(
        'select[data-collect-platform], [data-collect-platform] [role="combobox"]',
      )
      ?.focus({ preventScroll: true }),
  );
}

function open(options?: CollectOptions) {
  content.value = ['Articles'];
  durationInputs.value = defaultDurations();
  videoDays.value = 1;
  const source = options?.platform ?? 'x';
  platform.value = source;
  url.value = '';
  unsupportedLink.value = false;
  mode.value = options?.mode ?? 'authors';
  const preselected =
    options?.platform === 'youtube' || options?.platform === 'bilibili'
      ? options.accountId
      : options?.handle?.toLowerCase();
  void nextTick(() => {
    dialog.value?.showModal();
    void loadAccounts(source, preselected);
  });
}

function close() {
  dialog.value?.close();
}

function submit() {
  if (!canSubmit.value) return;
  if (mode.value === 'link') {
    const link = url.value.trim();
    if (youtube.value && isExplicitUnsupportedYoutubeLink(link)) {
      unsupportedLink.value = true;
      return;
    }
    if (bilibili.value && /\/(?:lists\/|collectiondetail|seriesdetail)/i.test(link)) {
      error.value = '不支持 B 站合集或系列链接，请粘贴单个视频网址。';
      return;
    }
    close();
    emit('submit', { request: { mode: 'link', url: link } });
    return;
  }
  close();
  if (videoPlatform.value) {
    if (youtubeDays.value === undefined) return;
    const ids = selectedIds.value.filter(id => typeof id === 'number');
    emit('submit', {
      request: {
        mode: bilibili.value ? 'bilibiliChannels' : 'youtubeChannels',
        accountIds: authorScope.value === 'specified' ? ids : null,
        days: youtubeDays.value,
      },
    });
    return;
  }
  const handles =
    authorScope.value === 'specified'
      ? selectedIds.value.filter(id => typeof id === 'string')
      : null;
  const single = handles?.length === 1 ? handles[0] : undefined;
  emit('submit', {
    request: {
      mode: 'authors',
      platform: 'x',
      content: [...content.value],
      articleMinutes: articleMinutes.value,
      postMinutes: postMinutes.value,
      author: single ?? handles,
    },
    name: accounts.value.find(a => a.handle === single)?.name,
  });
}

watch(authorScope, scope => {
  if (bilibili.value && scope === 'all') selectedIds.value = accounts.value.map(a => a.id);
});
defineExpose({ open });
</script>

<template>
  <dialog
    ref="dialog"
    class="collect-dialog"
    :class="{ 'yt-collect': videoPlatform, 'bili-collect': bilibili }"
    aria-labelledby="collect-modal-title"
  >
    <form @submit.prevent="submit">
      <template v-if="videoPlatform">
        <h2 id="collect-modal-title">发起采集</h2>
        <div class="strip" role="tablist" aria-label="采集方式" @keydown="moveTab">
          <button
            id="collect-authors-tab"
            ref="authorTab"
            type="button"
            role="tab"
            aria-controls="collect-authors-panel"
            :class="{ on: mode === 'authors' }"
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
            :class="{ on: mode === 'link' }"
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
          role="tabpanel"
          aria-labelledby="collect-authors-tab"
        >
          <div class="row">
            <strong>平台</strong>
            <SelectBox
              :model-value="platform"
              label="平台"
              :options="platformOptions"
              class="platform-select"
              data-collect-platform
              @update:model-value="changePlatform"
            />
            <small>{{ bilibili ? '单视频采逐字稿，多 P 仅建占位' : '仅普通视频' }}</small>
          </div>
          <div class="row">
            <strong>{{ bilibili ? '采集范围' : '视频采集时间' }}</strong>
            <span v-if="bilibili">最近</span>
            <input
              id="amount"
              v-model.number="videoDays"
              type="number"
              min="1"
              :max="maxU32"
              step="1"
              :aria-label="bilibili ? '采集范围' : '视频采集时间'"
              required
            />
            <span v-if="bilibili">个自然日（含今天）</span>
            <select v-else id="unit" aria-label="单位">
              <option>天</option>
            </select>
          </div>
          <div class="row" role="radiogroup" :aria-label="bilibili ? '采集对象' : '频道'">
            <strong>{{ bilibili ? '采集对象' : '频道' }}</strong>
            <label class="choice-line"
              ><input
                v-model="authorScope"
                class="choice-control"
                type="radio"
                name="scope"
                value="all"
              />{{ bilibili ? '全部 B 站 UP 主' : '全部' }}（{{ accounts.length }}）</label
            >
            <label class="choice-line"
              ><input
                v-model="authorScope"
                class="choice-control"
                type="radio"
                name="scope"
                value="specified"
              />{{ bilibili ? '指定 UP 主' : '手动指定' }}</label
            >
          </div>
          <template v-if="authorScope === 'specified' || bilibili">
            <div class="field">
              <input
                id="pick-search"
                ref="searchInput"
                v-model="query"
                type="search"
                :aria-label="bilibili ? '搜索 UP 主昵称、UID' : '搜索频道'"
                :placeholder="bilibili ? '搜索 UP 主昵称、UID' : '搜索频道名称、@账号'"
                autocomplete="off"
                spellcheck="false"
                :disabled="loading"
              />
            </div>
            <div class="checklist" role="group" aria-label="关注名单" :aria-busy="loading">
              <label v-for="a in filteredAccounts" :key="a.id">
                <input
                  v-model="selectedIds"
                  type="checkbox"
                  class="pick choice-control"
                  :value="a.id"
                  @change="bilibili && (authorScope = 'specified')"
                />{{ a.name }}
                <small>{{ bilibili ? `UID ${a.handle}` : `@${a.handle}` }}</small><small
                  v-if="a.platform !== 'x' && !a.enabled"
                  class="push"
                  >定时已暂停</small
                >
              </label>
              <p v-if="!filteredAccounts.length && !loading" class="empty">
                {{ bilibili ? '没有匹配的 UP 主' : '没有匹配的频道' }}
              </p>
            </div>
            <small id="picked" role="status"
              >已选 {{ selectedIds.length }} 个{{ bilibili ? ' UP 主' : '频道' }}</small
            >
          </template>
          <p v-if="loading" class="muted" role="status">正在读取关注名单…</p>
          <p v-else-if="authorScope === 'all' && !accounts.length" class="muted">
            {{
              bilibili
                ? '暂无已关注的 UP 主，请先在「关注管理」中添加。'
                : '暂无已关注的频道，请先在「关注管理」中添加。'
            }}
          </p>
          <p v-if="!bilibili" class="muted">
            从现在向前回溯。包括已暂停定时采集的频道，不改变定时进度。
          </p>
          <p v-if="bilibiliBusy && bilibili" class="muted" role="status">已有 B 站任务正在运行。</p>
          <p v-if="youtubeBusy" class="muted" role="status">已有 YouTube 任务正在运行。</p>
        </div>
        <div v-else id="collect-link-panel" role="tabpanel" aria-labelledby="collect-link-tab">
          <label class="field"
            >{{ bilibili ? '视频链接（自动识别 X / YouTube / B 站，无需先关注）' : '视频链接'
            }}<input
              id="video-link"
              v-model.trim="url"
              type="url"
              :placeholder="
                bilibili
                  ? 'https://www.bilibili.com/video/BV… 或 b23.tv/…'
                  : 'https://www.youtube.com/watch?v=…'
              "
              autocomplete="off"
              spellcheck="false"
              required
              @input="
                unsupportedLink = false;
                error = '';
              "
            />
          </label>
          <p v-if="bilibili">
            规则统一：单 P 或带 <code>?p=N</code> 直接采逐字稿；未带 <code>?p=N</code> 的多 P
            链接仅建立选集占位卡片，由你在选集页按需单集采集。
          </p>
          <p v-else class="muted">只采集这条普通视频，无需关注频道，也不会自动添加关注。</p>
        </div>
        <div class="error" role="alert">
          <template v-if="mode === 'authors'">
            {{
              error ||
              (invalidDuration
                ? bilibili
                  ? '采集范围必须为正整数天'
                  : '视频采集天数须为有效范围内的正整数。'
                : '')
            }}
          </template>
          <template v-else-if="error">{{ error }}</template>
          <template v-else-if="unsupportedLink">
            仅支持普通视频，不支持短视频、直播或播放列表。
          </template>
        </div>
        <div class="row end">
          <button type="button" @click="close">取消</button>
          <button type="submit" class="primary" :disabled="mode === 'authors' && !canSubmit">
            开始采集
          </button>
        </div>
      </template>
      <template v-else>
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
                :model-value="platform"
                label="平台"
                :options="platformOptions"
                class="platform-select"
                data-collect-platform
                @update:model-value="changePlatform"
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
                已选 {{ selectedIds.length }} 位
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
                  :key="a.id"
                  class="author-item"
                  :class="{ selected: selectedIds.includes(a.id) }"
                >
                  <input
                    v-model="selectedIds"
                    class="choice-control"
                    type="checkbox"
                    :value="a.id"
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
            <p class="tip">
              自动识别链接。YouTube 只采集链接指向的普通视频，不要求或新增关注；X
              原帖仍要求作者已启用。
            </p>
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
      </template>
    </form>
  </dialog>
</template>

<style scoped>
.platform-select {
  flex: 0 0 96px;
}
.collect-dialog:not(.yt-collect) {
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
.collect-dialog:not(.yt-collect)::backdrop {
  background: #172c4538;
}
.collect-dialog:not(.yt-collect) form {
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
.head h2 {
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
.panel .field {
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
.panel .duration-field {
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
