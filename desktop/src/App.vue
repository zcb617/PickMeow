<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue';
import { isTauri } from '@tauri-apps/api/core';
import devLogo from '../src-tauri/icons/icon-dev.svg';
import releaseLogo from '../src-tauri/icons/icon.svg';
import {
  listArticles,
  listShortPosts,
  repairMedia,
  setFavorite,
  type RepairProgress,
  type Row,
  type ShortPost,
} from './api/library';
import RepairStatus from './library/RepairStatus.vue';
import HighlightedText from './library/HighlightedText.vue';
import SearchSnippet from './library/SearchSnippet.vue';
import {
  articleMetrics as metrics,
  compareArticles,
  formatArticleMetric,
  type ArticleSort,
} from './library/articleView';
import { groupAuthors, groupDays, useFilters } from './library/useFilters';
import FavoriteButton from './library/FavoriteButton.vue';
import ImportButton from './library/ImportButton.vue';
import Reader from './library/Reader.vue';
import ShortPostPreview from './library/ShortPostPreview.vue';
import ShortPostReader from './library/ShortPostReader.vue';
import { shortPostRow } from './library/shortPostView';
import FollowManager from './collection/FollowManager.vue';
import BatchTasks from './collection/BatchTasks.vue';
import ApiServiceView from './ApiServiceView.vue';
import SystemSettingsView from './SystemSettingsView.vue';
import SelectBox from './SelectBox.vue';
import type { ApiServiceStatus } from './api/service';
import type { CollectionKind } from './api/collection';

const runtime = new URLSearchParams(location.search).get('runtime');
const logo = runtime === 'dev' || runtime === 'test' ? devLogo : releaseLogo;
const desktop = isTauri();
const view = ref<'library' | 'tasks' | 'follows' | 'api' | 'settings'>('library');
const libraryTabs = { articles: '长文', posts: '短文' } as const;
type LibraryTab = keyof typeof libraryTabs;
const libraryTab = ref<LibraryTab>('articles');
const short = computed(() => libraryTab.value === 'posts');
const apiStatus = ref<ApiServiceStatus>('stopped');
const tasks = ref<InstanceType<typeof BatchTasks>>();
const followCount = ref('—');
const taskBadge = ref('');
const collectNotice = ref('');
let noticeTimer: ReturnType<typeof setTimeout> | undefined;
function viewAuthor(handle: string) {
  selectLibraryTab('articles');
  view.value = 'library';
  reset();
  filters.author = `@${handle.toLowerCase()}`;
}
async function collectFollow(handle: string) {
  view.value = 'tasks';
  await nextTick();
  tasks.value?.openCollect({ handle });
}
async function handleCollected(id: string, content: CollectionKind, notice: string) {
  await showCollected(id, content === 'post' ? 'posts' : 'articles');
  collectNotice.value = notice;
  clearTimeout(noticeTimer);
  noticeTimer = setTimeout(() => {
    collectNotice.value = '';
  }, 6000);
}
const articles = ref<Row[]>([]);
const posts = ref<ShortPost[]>([]);
const postRows = computed(() => posts.value.map(shortPostRow));
const rows = computed(() => (short.value ? postRows.value : articles.value));
const articlesLoading = ref(desktop);
const articlesError = ref('');
const postsLoading = ref(false);
const postsError = ref('');
const loading = computed(() => (short.value ? postsLoading.value : articlesLoading.value));
const error = computed(() => (short.value ? postsError.value : articlesError.value));
const favoriteCount = computed(() => articles.value.filter(row => row.favorite).length);
const selected = ref('');
const directoryAuthors = computed(() => groupAuthors(articles.value));
const days = computed(() => groupDays(articles.value));
const postDays = computed(() => new Map(groupDays(postRows.value)));
const postAuthors = computed(
  () => new Map(groupAuthors(postRows.value).map(a => [a.handle, a.count])),
);
function directoryCount(longCount: number, shortCount = 0) {
  const count = postsLoading.value || postsError.value ? '—' : shortCount;
  return `${longCount} | ${count}`;
}
const { filters, authors, filtered, matches, searching, searchError, clearFilters } = useFilters(
  rows,
  selected,
  short,
);
const searchBox = ref<HTMLInputElement>();
const saving = ref(new Set<string>());
const saveError = ref('');
const expanded = ref(false);
const listOnly = ref(false);
const grid = ref<HTMLElement>();
const panes = ref<HTMLElement>();
const widthKey = 'library.listPercent';
const listPercent = ref(Number(localStorage.getItem(widthKey)) || 45);
const dragging = ref(false);

function resize(percent: number) {
  listPercent.value = Math.min(70, Math.max(30, percent));
}
function startResize(event: PointerEvent) {
  if (event.button !== 0 || !event.isPrimary) return;
  event.preventDefault();
  const splitter = event.currentTarget as HTMLElement;
  splitter.focus({ preventScroll: true });
  splitter.setPointerCapture(event.pointerId);
  dragging.value = true;
}
function moveResize(event: PointerEvent) {
  if (!dragging.value || !event.isPrimary || !panes.value) return;
  const { left, width } = panes.value.getBoundingClientRect();
  resize((100 * (event.clientX - left)) / width);
}
function saveWidth() {
  dragging.value = false;
  localStorage.setItem(widthKey, String(listPercent.value));
}
const statusOptions = [
  { value: '', label: '全部状态' },
  { value: 'missing', label: '缺媒体' },
  { value: 'excerpt', label: '仅摘录' },
  { value: 'unverified', label: '正文未核实' },
  { value: 'complete', label: '已归档' },
];
const authorOptions = computed(() => {
  const options = [{ value: '', label: '全部作者' }];
  if (filters.author && !authors.value.some(a => a.handle === filters.author)) {
    options.push({ value: filters.author, label: filters.author });
  }
  for (const a of authors.value) {
    options.push({ value: a.handle, label: `${a.name} ${a.handle}` });
  }
  return options;
});
const heading = computed(() =>
  filters.favorites
    ? '我的收藏'
    : filters.day ||
      authors.value.find(a => a.handle === filters.author)?.name ||
      filters.author ||
      (short.value ? '全部推文' : '全部文章'),
);
const sort = ref<ArticleSort>('published');
const descending = ref(true);
const visible = computed(() =>
  [...filtered.value].sort((a, b) =>
    compareArticles(a, b, sort.value, descending.value, matches.value),
  ),
);
const current = computed(
  () => visible.value.find(r => r.id === selected.value) ?? visible.value[0],
);

const articleCurrent = computed(() => {
  const row = current.value;
  return row && !('post' in row) ? row : undefined;
});
const postCurrent = computed(() => {
  const row = current.value;
  return row && 'post' in row ? row : undefined;
});

let postsGeneration = 0;
async function refreshPosts(preserveSelection = false) {
  const reading = preserveSelection ? postCurrent.value?.id : undefined;
  const generation = ++postsGeneration;
  postsLoading.value = !posts.value.length;
  postsError.value = '';
  try {
    const result = await listShortPosts();
    if (generation === postsGeneration) {
      if (!selected.value && reading && postCurrent.value?.id === reading) selected.value = reading;
      posts.value = result;
    }
  } catch (e) {
    if (generation === postsGeneration) postsError.value = String(e);
  } finally {
    if (generation === postsGeneration) postsLoading.value = false;
  }
}

function selectLibraryTab(tab: LibraryTab) {
  if (libraryTab.value === tab) return;
  libraryTab.value = tab;
  filters.status = '';
  filters.favorites = false;
  resetPosition();
  if (desktop && tab === 'posts' && postsError.value) void refreshPosts();
}

function moveLibraryTab(event: KeyboardEvent) {
  const next =
    event.key === 'Home'
      ? 'articles'
      : event.key === 'End'
        ? 'posts'
        : short.value
          ? 'articles'
          : 'posts';
  selectLibraryTab(next);
  document.getElementById(`library-tab-${next}`)?.focus();
}

function openFavorites() {
  const alreadyFavorite = view.value === 'library' && !short.value && filters.favorites;
  selectLibraryTab('articles');
  filters.favorites = !alreadyFavorite;
  view.value = 'library';
}

function changeSort(key: ArticleSort) {
  descending.value = key !== sort.value || !descending.value;
  sort.value = key;
  resetPosition();
}
function resetPosition() {
  selected.value = '';
  expanded.value = false;
  grid.value?.scrollTo(0, 0);
}
watch(filters, resetPosition);
function selectBranch(key: 'day' | 'author', value: string) {
  const other = key === 'day' ? 'author' : 'day';
  const deselect = view.value === 'library' && filters[key] === value && !filters[other];
  filters[other] = '';
  filters[key] = deselect ? '' : value;
  view.value = 'library';
}
function reset() {
  clearFilters();
  resetPosition();
}
async function toggleFavorite(row: Row) {
  if (saving.value.has(row.id)) return;
  saving.value.add(row.id);
  saveError.value = '';
  const enabled = !row.favorite;
  try {
    await setFavorite(row.id, enabled);
    const target = articles.value.find(r => r.id === row.id);
    if (target) target.favorite = enabled;
    if (!current.value) expanded.value = false;
  } catch (e) {
    saveError.value = `个人收藏未保存：${e}`;
  } finally {
    saving.value.delete(row.id);
  }
}
async function refresh() {
  articlesLoading.value = true;
  articlesError.value = '';
  try {
    articles.value = await listArticles();
    if (!short.value) reset();
  } catch (e) {
    articlesError.value = String(e);
  } finally {
    articlesLoading.value = false;
  }
}

function retryLibrary() {
  if (short.value) void refreshPosts();
  else void refresh();
}
async function updateBatchRows() {
  // A batch can be running behind the reader. Keep its filters and selection.
  const reading = articleCurrent.value?.id;
  try {
    const updated = await listArticles();
    if (!selected.value && articleCurrent.value?.id === reading && reading)
      selected.value = reading;
    articles.value = updated;
    void tasks.value?.refresh();
  } catch (e) {
    articlesError.value = String(e);
  }
}
const batchRepairing = ref(false);
const repairing = ref<{ id: string; title: string; progress?: RepairProgress }>();
const mediaNotice = ref('');
async function repair(row: Row) {
  if (repairing.value || batchRepairing.value) return;
  repairing.value = { id: row.id, title: row.title };
  const task = repairing.value;
  mediaNotice.value = '';
  try {
    const result = await repairMedia(row.id, progress => {
      task.progress = progress;
    });
    // Update only the repaired row. The first visible row may be selected implicitly.
    const target = articles.value.find(item => item.id === row.id);
    if (target) {
      if (articleCurrent.value?.id === target.id) selected.value = target.id;
      target.missing = result.remaining.length;
    }
    if (result.saved) void tasks.value?.refresh();
    const pending = result.remaining.length
      ? `，仍缺 ${result.remaining.length} 项：${result.remaining.join('；')}`
      : '，媒体已补齐';
    mediaNotice.value = `《${row.title}》已补采 ${result.saved} 项${pending}`;
  } catch (e) {
    mediaNotice.value = `《${row.title}》补采未完成：${e}`;
  } finally {
    repairing.value = undefined;
  }
}
async function showCollected(id: string, tab: LibraryTab = 'articles') {
  view.value = 'library';
  selectLibraryTab(tab);
  reset();
  tasks.value?.refresh();
  if (tab === 'posts') await refreshPosts();
  else await refresh();
  await nextTick(); // Let filter watchers reset the previous selection first.
  if (libraryTab.value !== tab) return;
  listOnly.value = false;
  selected.value = id;
  await nextTick();
  grid.value?.querySelector('.selected')?.scrollIntoView({ block: 'nearest' });
}
function selectRow(id: string, expand = false) {
  selected.value = id;
  if (short.value || expand) listOnly.value = false;
  if (expand && !short.value) expanded.value = true;
}

function keydown(event: KeyboardEvent) {
  if (
    view.value !== 'library' ||
    document.querySelector('dialog[open]') ||
    document.fullscreenElement ||
    event.isComposing
  )
    return;
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'f' && searchBox.value) {
    event.preventDefault();
    searchBox.value.select();
    return;
  }
  if (event.target instanceof HTMLInputElement || event.target instanceof HTMLSelectElement) return;
  if (event.key === 'Escape') expanded.value = false;
  if (!['ArrowDown', 'ArrowUp'].includes(event.key) || !current.value) return;
  event.preventDefault();
  const row =
    visible.value[visible.value.indexOf(current.value) + (event.key === 'ArrowDown' ? 1 : -1)];
  if (row) {
    selected.value = row.id;
    nextTick(() => grid.value?.querySelector('.selected')?.scrollIntoView({ block: 'nearest' }));
  }
}
onMounted(() => {
  if (desktop) {
    void refresh();
    void refreshPosts();
  }
  window.addEventListener('keydown', keydown);
});
onUnmounted(() => {
  clearTimeout(noticeTimer);
  window.removeEventListener('keydown', keydown);
});
</script>

<template>
  <div class="workspace">
    <aside>
      <header>
        <img :src="logo" width="32" height="32" alt="" />
        <div>拾喵<span class="brand-subtitle">个人内容工作台</span></div>
      </header>
      <nav aria-label="素材目录">
        <h2>内容来源</h2>
        <details open>
          <summary>X 推特</summary>
          <button
            class="node"
            :aria-pressed="
              view === 'library' && !filters.day && !filters.author && !filters.favorites
            "
            @click="
              view = 'library';
              reset();
            "
          >
            全部文章 <span>{{ directoryCount(articles.length, posts.length) }}</span>
          </button>
          <details class="branch">
            <summary>按时间</summary>
            <button
              v-for="[day, count] in days"
              :key="day"
              class="node"
              :aria-pressed="view === 'library' && filters.day === day"
              @click="selectBranch('day', day)"
            >
              {{ day }} <span>{{ directoryCount(count, postDays.get(day)) }}</span>
            </button>
          </details>
          <details class="branch">
            <summary>按作者</summary>
            <button
              v-for="a in directoryAuthors"
              :key="a.handle"
              class="node"
              :aria-pressed="view === 'library' && filters.author === a.handle"
              :title="`${a.name} ${a.handle}`"
              @click="selectBranch('author', a.handle)"
            >
              <span class="name">{{ a.name }}</span><span>{{
                directoryCount(a.count, postAuthors.get(a.handle))
              }}</span>
            </button>
          </details>
        </details>
      </nav>
      <div class="personal">
        <button
          class="node"
          :aria-pressed="view === 'library' && filters.favorites"
          @click="openFavorites"
        >
          我的收藏 <span>{{ favoriteCount }}</span>
        </button>
        <button
          v-if="desktop"
          class="node"
          :aria-pressed="view === 'tasks'"
          @click="
            view = 'tasks';
            tasks?.refresh();
          "
        >
          采集任务 <span :class="{ warn: taskBadge.includes('待处理') }">{{ taskBadge }}</span>
        </button>
        <button
          v-if="desktop"
          class="node"
          :aria-pressed="view === 'follows'"
          @click="view = 'follows'"
        >
          关注管理 <span>{{ followCount }}</span>
        </button>
        <button v-if="desktop" class="node" :aria-pressed="view === 'api'" @click="view = 'api'">
          接口服务
          <span
            :class="{ warn: apiStatus === 'failed' }"
            :style="apiStatus === 'running' ? { color: '#16744c' } : {}"
            >{{ { stopped: '已关闭', running: '运行中', failed: '异常' }[apiStatus] }}</span
          >
        </button>
        <button
          v-if="desktop"
          class="node"
          :aria-pressed="view === 'settings'"
          @click="view = 'settings'"
        >
          系统设置
        </button>
      </div>
    </aside>
    <BatchTasks
      v-if="desktop"
      v-show="view === 'tasks'"
      ref="tasks"
      :active="view === 'tasks'"
      :single-repair="!!repairing"
      @updated="updateBatchRows"
      @posts-changed="refreshPosts(true)"
      @article="showCollected"
      @collected="handleCollected"
      @repairing="batchRepairing = $event"
      @badge="taskBadge = $event"
    />
    <FollowManager
      v-if="desktop"
      v-show="view === 'follows'"
      :active="view === 'follows'"
      @count="followCount = $event"
      @view="viewAuthor"
      @collect="collectFollow"
    />
    <ApiServiceView
      v-if="desktop"
      v-show="view === 'api'"
      :active="view === 'api'"
      @status="apiStatus = $event"
    />
    <SystemSettingsView v-if="desktop && view === 'settings'" />
    <main v-show="view === 'library'" :class="{ favorites: filters.favorites }">
      <header>
        <strong>素材库</strong>
        <div
          class="library-tabs"
          role="tablist"
          aria-label="素材类型"
          @keydown.left.prevent="moveLibraryTab"
          @keydown.right.prevent="moveLibraryTab"
          @keydown.home.prevent="moveLibraryTab"
          @keydown.end.prevent="moveLibraryTab"
        >
          <button
            v-for="(label, tab) in libraryTabs"
            :id="`library-tab-${tab}`"
            :key="tab"
            role="tab"
            type="button"
            aria-controls="library-panel"
            :aria-selected="libraryTab === tab"
            :tabindex="libraryTab === tab ? 0 : -1"
            @click="selectLibraryTab(tab)"
          >
            {{ label }}
          </button>
        </div>
        <span class="library-heading">/ {{ heading }}</span>
      </header>
      <div
        id="library-panel"
        class="library-panel"
        role="tabpanel"
        :aria-labelledby="`library-tab-${libraryTab}`"
      >
        <div v-if="desktop" v-show="!error && !loading && !expanded" class="filters">
          <template v-if="rows.length">
            <input
              ref="searchBox"
              v-model="filters.query"
              type="search"
              aria-label="搜索本地素材"
              :placeholder="short ? '搜索推文、引用、作者' : '搜索标题、正文、作者（支持拼音）'"
              :title="
                short
                  ? '空格组合关键词 · Ctrl+F'
                  : '作者支持全拼、首字母和混拼 · 空格组合关键词 · Ctrl+F'
              "
            />
            <button v-if="filters.day" @click="filters.day = ''">{{ filters.day }} ×</button>
            <SelectBox
              v-model="filters.author"
              class="author-filter"
              label="筛选作者"
              :options="authorOptions"
            />
            <SelectBox
              v-if="!short"
              v-model="filters.status"
              label="归档状态"
              :options="statusOptions"
            />
            <button @click="reset">重置</button>
            <span class="count" aria-live="polite">{{
              searching ? '检索中…' : `${visible.length} / ${rows.length} ${short ? '条' : '篇'}`
            }}</span>
            <button @click="listOnly = !listOnly">{{ listOnly ? '显示预览' : '仅列表' }}</button>
          </template>
          <div v-show="!short" class="toolbar-actions">
            <ImportButton @imported="refresh" />
          </div>
        </div>
        <div v-if="collectNotice" role="status" class="media-result">
          <span>{{ collectNotice }}</span><button @click="collectNotice = ''">关闭</button>
        </div>
        <RepairStatus
          v-if="!short && repairing"
          :title="repairing.title"
          :progress="repairing.progress"
        />
        <div v-else-if="!short && mediaNotice" class="media-result" role="status">
          <span>{{ mediaNotice }}</span><button @click="mediaNotice = ''">关闭</button>
        </div>
        <section v-if="!desktop || error || loading || !rows.length" class="empty" role="status">
          <template v-if="!desktop"
            ><h1>界面预览</h1>
            <p>运行 npm run tauri dev 打开桌面素材库。</p></template
          >
          <template v-else-if="error"
            ><h1>无法打开本地素材库</h1>
            <p>{{ error }}</p>
            <button @click="retryLibrary">重试</button></template
          >
          <h1 v-else-if="loading">正在打开素材库…</h1>
          <template v-else-if="short">
            <h1>素材库暂无推文</h1>
            <p>可在「采集任务 → 采集配置」中开启 X 短文定时采集。</p>
          </template>
          <template v-else-if="filters.author"
            ><h1>{{ filters.author }} 暂无已采集文章</h1>
            <button @click="reset">返回全部文章</button></template
          >
          <template v-else
            ><h1>素材库暂无文章</h1>
            <p>前往左侧「采集任务」发起采集，或点击上方「导入归档」选择已有 X 目录。</p></template
          >
        </section>
        <template v-else>
          <div v-if="!short && saveError" class="notice" role="alert">
            {{ saveError }} <button @click="saveError = ''">关闭</button>
          </div>
          <div
            ref="panes"
            class="panes"
            :class="{ dragging }"
            :style="{ '--list-width': listPercent + '%' }"
          >
            <section
              v-show="!expanded"
              ref="grid"
              class="grid"
              :class="{ full: listOnly || !current, 'short-grid': short }"
              :aria-label="short ? '推文列表' : '文章列表'"
            >
              <table>
                <thead>
                  <tr>
                    <th>
                      {{ short ? '推文' : '文章标题'
                      }}<span
                        v-if="!short && matches"
                        title="作者和账号优先，其次是标题、摘录、正文；同级按所选列排序"
                      >
                        · 相关度优先</span
                      >
                    </th>
                    <th class="author">作者</th>
                    <th class="date">
                      <button @click="changeSort('published')">
                        发布时间{{ sort === 'published' ? (descending ? ' ↓' : ' ↑') : '' }}
                      </button>
                    </th>
                    <th v-for="(label, key) in metrics" :key="key" :class="key">
                      <button @click="changeSort(key)">
                        {{ label }}{{ sort === key ? (descending ? ' ↓' : ' ↑') : '' }}
                      </button>
                    </th>
                  </tr>
                </thead>
                <tbody>
                  <tr
                    v-for="row in visible"
                    :key="`${libraryTab}:${row.id}`"
                    :class="{ selected: row.id === current?.id }"
                    @click="selectRow(row.id)"
                    @dblclick="selectRow(row.id, true)"
                  >
                    <td v-if="'post' in row"><ShortPostPreview :post="row.post" /></td>
                    <td v-else :title="row.title">
                      <FavoriteButton
                        :saved="row.favorite"
                        :busy="saving.has(row.id)"
                        @toggle="toggleFavorite(row)"
                      />
                      <span v-if="row.missing" class="warn" :title="`缺 ${row.missing} 项媒体`"
                        >●
                      </span>
                      <small v-else-if="filters.status === 'missing'">已补齐</small>
                      <small v-if="row.state !== 'full'">{{
                        row.state === 'excerpt' ? '仅摘录' : '未核实'
                      }}</small>
                      <HighlightedText :text="row.title" :spans="matches?.get(row.id)?.title" />
                      <SearchSnippet v-if="matches" :snippet="matches.get(row.id)?.snippet" />
                    </td>
                    <td :title="row.handle">
                      <HighlightedText
                        :text="row.author"
                        :spans="short ? undefined : matches?.get(row.id)?.author"
                      />
                    </td>
                    <td :title="row.published ?? '时间未知'">
                      {{ row.published?.slice(5, 16).replace('T', ' ') ?? '未知' }}
                    </td>
                    <td v-for="(_, key) in metrics" :key="key" :class="key">
                      {{ formatArticleMetric(row[key]) }}
                    </td>
                  </tr>
                </tbody>
              </table>
              <p v-if="!visible.length && !searching" class="no-result">
                {{
                  searchError ||
                  (filters.favorites && !favoriteCount
                    ? '尚未收藏文章，点击标题旁的星标即可收藏。'
                    : short
                      ? '没有符合条件的推文。'
                      : '没有符合条件的文章。')
                }}
                <button @click="reset">清空筛选</button>
              </p>
            </section>
            <div
              v-if="current && !listOnly && !expanded"
              class="splitter"
              role="separator"
              tabindex="0"
              aria-orientation="vertical"
              :aria-label="short ? '推文列表宽度' : '文章列表宽度'"
              title="左右拖动调整宽度，双击恢复默认"
              aria-valuemin="30"
              aria-valuemax="70"
              :aria-valuenow="Math.round(listPercent)"
              @pointerdown="startResize"
              @pointermove="moveResize"
              @lostpointercapture="saveWidth"
              @keydown.left.prevent="
                resize(listPercent - 2);
                saveWidth();
              "
              @keydown.right.prevent="
                resize(listPercent + 2);
                saveWidth();
              "
              @dblclick="
                resize(45);
                saveWidth();
              "
            />
            <Reader
              v-if="articleCurrent && !listOnly"
              :active="view === 'library'"
              :row="articleCurrent"
              :hit="matches?.get(articleCurrent.id)"
              :expanded="expanded"
              :saving="saving.has(articleCurrent.id)"
              :repairing="repairing?.id ?? ''"
              :batch-repairing="batchRepairing"
              :refresh-articles="updateBatchRows"
              @repair="repair(articleCurrent)"
              @favorite="toggleFavorite(articleCurrent)"
              @toggle="expanded = !expanded"
            />
            <ShortPostReader
              v-else-if="postCurrent && !listOnly && view === 'library'"
              :key="postCurrent.id"
              :post="postCurrent.post"
              :published="postCurrent.published"
            />
          </div>
        </template>
      </div>
      <footer>
        本地素材库 · {{ short ? 'X 推文' : 'X Articles' }}
        <span v-if="rows.length">{{
          short ? '上下键切换' : '上下键切换　双击展开　Esc 返回'
        }}</span>
      </footer>
    </main>
  </div>
</template>

<style>
@import './workspace.css';
</style>
