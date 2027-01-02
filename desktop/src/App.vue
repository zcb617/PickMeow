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
  setShortPostFavorite,
  type RepairProgress,
  type Row,
  type ShortPost,
} from './api/library';
import RepairStatus from './library/RepairStatus.vue';
import { compareArticles, type ArticleSort } from './library/articleView';
import { groupAuthors, groupDays, useFilters } from './library/useFilters';
import FavoriteArticleReader from './library/FavoriteArticleReader.vue';
import FavoriteButton from './library/FavoriteButton.vue';
import FavoriteSources from './library/FavoriteSources.vue';
import ImportButton from './library/ImportButton.vue';
import Reader from './library/Reader.vue';
import XSourceTable from './library/XSourceTable.vue';
import ShortPostReader from './library/ShortPostReader.vue';
import { displayHandle, shortPostRow, type LibraryRow } from './library/shortPostView';
import YoutubeLibrary from './library/YoutubeLibrary.vue';
import BilibiliLibrary from './library/BilibiliLibrary.vue';
import BilibiliIcon from './library/BilibiliIcon.vue';
import { useBilibiliLibrary } from './library/useBilibiliLibrary';
import { bilibiliChannelId } from './api/bilibili';
import YoutubePlayback from './library/YoutubePlayback.vue';
import { provideYoutubePlayback } from './library/useYoutubePlayback';
import { updateWindowSettings, windowSettings } from './api/window';
import { useYoutubeLibrary } from './library/useYoutubeLibrary';
import FollowManager from './collection/FollowManager.vue';
import BatchTasks from './collection/BatchTasks.vue';
import ApiServiceView from './ApiServiceView.vue';
import SystemSettingsView from './SystemSettingsView.vue';
import { useYtdUpdates } from './useYtdUpdates';
import HarnessUpdateDialog from './HarnessUpdateDialog.vue';
import { aboutInfo } from './api/about';
import { useUpdates } from './useUpdates';
import SelectBox from './SelectBox.vue';
import type { ApiServiceStatus, HarnessOverviewDto } from './api/service';
import type { CollectionKind } from './api/collection';

const runtime = new URLSearchParams(location.search).get('runtime');
const logo = runtime === 'dev' || runtime === 'test' ? devLogo : releaseLogo;
const desktop = isTauri();
const view = ref<'library' | 'youtube' | 'bilibili' | 'tasks' | 'follows' | 'api' | 'settings'>(
  'library',
);
const libraryTabs = { articles: '长文', posts: '短文' } as const;
type LibraryTab = keyof typeof libraryTabs;
type FavoriteSource = LibraryTab | 'youtube' | 'bilibili';
const libraryTab = ref<LibraryTab>('articles');
const favoriteSource = ref<FavoriteSource | null>(null);
const favorites = computed(() => favoriteSource.value !== null);
const youtubeFavorites = computed(() => favoriteSource.value === 'youtube');
const bilibiliFavorites = computed(() => favoriteSource.value === 'bilibili');
const xFavorites = computed(
  () => favoriteSource.value === 'articles' || favoriteSource.value === 'posts',
);
const xTab = computed(() =>
  favoriteSource.value === 'articles' || favoriteSource.value === 'posts'
    ? favoriteSource.value
    : libraryTab.value,
);
const short = computed(() => xTab.value === 'posts');
const apiStatus = ref<ApiServiceStatus>('stopped');
const apiServiceView = ref<InstanceType<typeof ApiServiceView>>();
const harnessUpdateDialog = ref<InstanceType<typeof HarnessUpdateDialog>>();
const harnessOverview = ref<HarnessOverviewDto>();
const outdatedItems = computed(
  () => harnessOverview.value?.items.filter(i => i.status === 'outdated') ?? [],
);
const errorItems = computed(
  () => harnessOverview.value?.items.filter(i => i.status === 'error') ?? [],
);
const harnessBadge = computed(() =>
  outdatedItems.value.length ? '需更新' : errorItems.value.length ? '配置异常' : '',
);
const apiTitle = computed(() => {
  const details: string[] = [];
  if (outdatedItems.value.length)
    details.push(
      `${outdatedItems.value.length} 个代理需更新：${outdatedItems.value.map(i => i.name).join('、')}`,
    );
  if (errorItems.value.length)
    details.push(
      `${errorItems.value.length} 个代理检测异常：${errorItems.value.map(i => i.name).join('、')}`,
    );
  const status = {
    running: '接口服务运行中',
    stopped: '接口服务已关闭',
    failed: '接口服务启动异常',
  }[apiStatus.value];
  return [status, ...details].join(' · ');
});
let startupHarnessPromptEvaluated = false;
function harnessPromptBlocked() {
  return view.value === 'api' || !!document.querySelector('dialog[open]');
}
async function receiveHarness(overview: HarnessOverviewDto | undefined) {
  harnessOverview.value = overview;
  if (!desktop || !overview || startupHarnessPromptEvaluated) return;
  startupHarnessPromptEvaluated = true;
  if (!overview.items.some(item => item.status === 'outdated') || harnessPromptBlocked()) return;
  try {
    const { version } = await aboutInfo();
    if (localStorage.getItem('harness.updatePrompt.dismissedVersion') === version) return;
    // Loading version metadata must not open a second modal or cover the API page entered meanwhile.
    if (harnessPromptBlocked()) return;
    harnessUpdateDialog.value?.open(overview, version);
  } catch {
    // The sidebar remains available when version metadata cannot be read.
  }
}
async function refreshHarness() {
  await apiServiceView.value?.refreshHarness();
}
const updates = useUpdates(desktop);
const ytdUpdates = useYtdUpdates(desktop);
watch(
  () => view.value === 'settings',
  active => {
    if (active && desktop) {
      void updates.refresh();
      void ytdUpdates.refresh();
    }
  },
);
const ytdNotice = computed(() => {
  const ytd = ytdUpdates.status.value;
  if (!ytd) return undefined;
  if (ytd.compatibility === 'missing') {
    return { label: '需处理', kind: 'warn', title: '未检测到视频采集引擎 ytd' };
  }
  if (ytd.compatibility === 'incompatible') {
    return {
      label: '需处理',
      kind: 'warn',
      title: `ytd ${ytd.installedVersion ?? ''} 与拾喵不兼容，请升级至 ${ytd.recommendedVersion}+`,
    };
  }
  if (ytd.phase === 'updating') {
    return { label: '更新中', kind: 'info', title: '正在更新视频采集引擎 ytd' };
  }
  if (ytd.compatibility === 'updateRecommended' || ytd.updateAvailable) {
    return {
      label: '可更新',
      kind: 'info',
      title: `ytd ${ytd.installedVersion ?? ''} 建议升级至 ${ytd.latestVersion ?? ytd.recommendedVersion}，点击前往更新`,
    };
  }
  return undefined;
});
const appUpdateBadge = computed(() => {
  const labels: Record<string, string> = {
    available: '可更新',
    downloading: '下载中',
    ready: '待安装',
    installing: '安装中',
  };
  return labels[updates.phase.value] ?? '';
});
const updateBadge = computed(() => appUpdateBadge.value || ytdNotice.value?.label);
const updateBadgeKind = computed(() =>
  appUpdateBadge.value
    ? updates.phase.value === 'ready'
      ? 'warn'
      : 'info'
    : ytdNotice.value?.kind,
);
const appUpdateTitle = computed(() => {
  const latest = updates.update.value?.latest ?? '';
  switch (updates.phase.value) {
    case 'available':
      return `发现新版本 ${latest}，点击前往更新`;
    case 'downloading':
      return `正在下载新版本 ${latest}（${updates.update.value?.percent ?? 0}%）`;
    case 'ready':
      return `新版本 ${latest} 已下载，点击前往重启安装`;
    case 'installing':
      return `正在安装新版本 ${latest}`;
    default:
      return undefined;
  }
});
const updateTitle = computed(
  () => [appUpdateTitle.value, ytdNotice.value?.title].filter(Boolean).join(' · ') || undefined,
);
const tasks = ref<InstanceType<typeof BatchTasks>>();
const followCount = ref('—');
const taskBadge = ref('');
const bilibiliTaskPlatform = ref(false);
const bilibiliFollowPlatform = ref(false);
const collectNotice = ref('');
let noticeTimer: ReturnType<typeof setTimeout> | undefined;
const favoriteToast = ref(false);
let favoriteToastTimer: ReturnType<typeof setTimeout> | undefined;
const collectionLayout = computed(
  () =>
    view.value === 'follows' ||
    view.value === 'tasks' ||
    view.value === 'youtube' ||
    view.value === 'bilibili' ||
    (view.value === 'library' && xFavorites.value),
);
const youtube = useYoutubeLibrary(youtubeFavorites);
const bilibili = useBilibiliLibrary(bilibiliFavorites);
const {
  catalog: bilibiliCatalog,
  catalogReady: bilibiliCatalogReady,
  days: bilibiliDays,
  channels: bilibiliChannels,
  filters: bilibiliFilters,
} = bilibili;
const bilibiliVideoNotice = ref('');
const bilibiliProfileRevision = ref(0);
function openBilibiliLibrary(channelId = '', day = '') {
  favoriteSource.value = null;
  bilibiliVideoNotice.value = '';
  bilibili.selected.value = '';
  bilibili.resetFilters(channelId, day);
  view.value = 'bilibili';
}
async function openBilibiliVideos(accountId: number) {
  try {
    const channelId = await bilibiliChannelId(accountId);
    if (channelId) openBilibiliLibrary(channelId);
  } catch (reason) {
    openBilibiliLibrary();
    bilibiliVideoNotice.value = `无法打开该 UP 主素材：${reason}`;
  }
}
async function openBilibiliTasks() {
  view.value = 'tasks';
  await nextTick();
  tasks.value?.selectPlatform('bilibili');
}
async function collectBilibili(accountId: number) {
  await openBilibiliTasks();
  tasks.value?.openCollect({ platform: 'bilibili', accountId });
}
async function openBilibiliSettings() {
  await openBilibiliTasks();
  tasks.value?.openBilibiliSettings();
}
function bilibiliProfileChanged() {
  bilibiliProfileRevision.value++;
  bilibili.refresh();
}
function openBilibiliVideo(id: string, notice?: string) {
  openBilibiliLibrary();
  const [bvid, part] = id.split('_p');
  bilibili.selected.value = bvid;
  bilibili.selectedPart.value = part ? Number(part) : 1;
  bilibiliVideoNotice.value = notice ?? '';
}
const playback = provideYoutubePlayback();
const { session: youtubePlayback, anchor: youtubeAnchor } = playback;
const inlineYoutubePlayback = computed(
  () => view.value === 'youtube' && youtube.selected.value === youtubePlayback.value?.id,
);
const windowPreferences = ref({ closeToTray: false, floatYoutubePlayback: true });
const windowBusy = ref(true);
const windowError = ref('');

async function loadWindowPreferences() {
  try {
    windowPreferences.value = await windowSettings();
  } catch (reason) {
    windowError.value = String(reason);
  } finally {
    windowBusy.value = false;
  }
}
async function toggleWindowPreference(key: keyof typeof windowPreferences.value) {
  if (windowBusy.value) return;
  windowBusy.value = true;
  windowError.value = '';
  try {
    windowPreferences.value = await updateWindowSettings({
      ...windowPreferences.value,
      [key]: !windowPreferences.value[key],
    });
  } catch (reason) {
    windowError.value = String(reason);
  } finally {
    windowBusy.value = false;
  }
}
watch([inlineYoutubePlayback, windowPreferences], ([inline, settings]) => {
  if (!inline && !settings.floatYoutubePlayback) playback.stop();
});

async function restoreYoutubePlayback() {
  const video = youtubePlayback.value;
  if (!video) return;
  openYoutubeLibrary(video.channelId);
  youtube.selected.value = video.id;
  await nextTick();
  youtubeAnchor.value?.area.scrollIntoView({ block: 'nearest' });
}
const {
  catalog: youtubeCatalog,
  catalogReady: youtubeCatalogReady,
  channels: youtubeChannels,
  days: youtubeDays,
  filters: youtubeFilters,
  favoriteCount: youtubeFavoriteCount,
} = youtube;
const youtubeVideoNotice = ref('');
const youtubeProfileRevision = ref(0);
function youtubeProfileChanged() {
  youtubeProfileRevision.value++;
  youtube.refresh();
}
function openYoutubeLibrary(channelId = '', day = '') {
  favoriteSource.value = null;
  youtubeVideoNotice.value = '';
  youtube.selected.value = '';
  youtube.resetFilters(channelId, day);
  view.value = 'youtube';
}
function openYoutubeVideos(accountId: number) {
  openYoutubeLibrary();
  youtubeFilters.value.followId = accountId;
}
async function openYoutubeTasks() {
  view.value = 'tasks';
  await nextTick();
  tasks.value?.selectPlatform('youtube');
}
async function collectYoutube(accountId: number) {
  view.value = 'tasks';
  await nextTick();
  tasks.value?.openCollect({ platform: 'youtube', accountId });
}
async function openYoutubeSettings() {
  view.value = 'tasks';
  await nextTick();
  tasks.value?.openYoutubeSettings();
}
function openYoutubeVideo(id: string, notice?: string) {
  openYoutubeLibrary();
  youtubeVideoNotice.value = notice ?? '';
  youtube.selected.value = id;
}
function openXLibrary() {
  favoriteSource.value = null;
  view.value = 'library';
  reset();
}
function viewAuthor(handle: string) {
  selectLibraryTab('articles');
  openXLibrary();
  filters.value.author = `@${handle.toLowerCase()}`;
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
const favoriteCounts = computed(() => ({
  articles:
    articlesLoading.value || articlesError.value
      ? null
      : articles.value.filter(row => row.favorite).length,
  posts:
    postsLoading.value || postsError.value
      ? null
      : posts.value.filter(post => post.favorite).length,
  youtube: youtubeFavoriteCount.value,
  bilibili: bilibili.favoriteCount.value,
}));
const totalFavorites = computed(() => {
  const { articles, posts, youtube, bilibili } = favoriteCounts.value;
  return articles === null || posts === null || youtube === null || bilibili === null
    ? '—'
    : articles + posts + youtube + bilibili;
});
const xFavoriteCount = computed(() => favoriteCounts.value[xTab.value]);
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
  xFavorites,
);
const searchBox = ref<HTMLInputElement>();
const saving = ref(new Set<string>());
const saveError = ref('');
const expanded = ref(false);
const libraryListOnly = ref(false);
const favoriteListOnly = ref(false);
const listOnly = computed({
  get: () => (xFavorites.value ? favoriteListOnly.value : libraryListOnly.value),
  set: value => {
    if (xFavorites.value) favoriteListOnly.value = value;
    else libraryListOnly.value = value;
  },
});
const grid = ref<HTMLElement>();
const sourceTable = ref<InstanceType<typeof XSourceTable>>();
const panes = ref<HTMLElement>();
const widthKey = 'library.listPercent';
const clampWidth = (percent: number) => Math.min(70, Math.max(30, percent));
const listPercent = ref(clampWidth(Number(localStorage.getItem(widthKey)) || 45));
let drag:
  | {
      pointer: number;
      splitter: HTMLElement;
      left: number;
      width: number;
      down: number;
      latest?: number;
      applied: number;
      frame?: number;
    }
  | undefined;

function saveWidth(percent: number) {
  listPercent.value = percent;
  localStorage.setItem(widthKey, String(percent));
}
function startResize(event: PointerEvent) {
  if (event.button !== 0 || !event.isPrimary || drag || !panes.value) return;
  const { left, width } = panes.value.getBoundingClientRect();
  if (!width) return;
  event.preventDefault();
  const splitter = event.currentTarget as HTMLElement;
  splitter.focus({ preventScroll: true });
  splitter.setPointerCapture(event.pointerId);
  sourceTable.value?.beginResize();
  drag = {
    pointer: event.pointerId,
    splitter,
    left,
    width,
    down: event.clientX,
    applied: listPercent.value,
  };
  panes.value.classList.add('dragging');
}
function moveResize(event: PointerEvent) {
  const gesture = drag;
  if (!gesture || event.pointerId !== gesture.pointer) return;
  gesture.latest = event.clientX;
  if (gesture.frame !== undefined) return;
  gesture.frame = requestAnimationFrame(() => {
    gesture.frame = undefined;
    const percent = dragWidth(gesture);
    if (percent !== gesture.applied) {
      sourceTable.value?.moveResize(percent);
      gesture.splitter.setAttribute('aria-valuenow', String(Math.round(percent)));
      gesture.applied = percent;
    }
  });
}
function dragWidth(gesture: NonNullable<typeof drag>) {
  return gesture.latest === undefined
    ? gesture.applied
    : clampWidth((100 * (gesture.latest - gesture.left)) / gesture.width);
}
function finishResize(event: PointerEvent) {
  const gesture = drag;
  if (!gesture || event.pointerId !== gesture.pointer) return;
  drag = undefined;
  if (
    event.type === 'pointerup' &&
    (gesture.latest !== undefined || event.clientX !== gesture.down)
  ) {
    gesture.latest = event.clientX;
  }
  if (gesture.frame !== undefined) cancelAnimationFrame(gesture.frame);
  const percent = dragWidth(gesture);
  panes.value?.classList.remove('dragging');
  sourceTable.value?.endResize(percent);
  gesture.splitter.setAttribute('aria-valuenow', String(Math.round(percent)));
  saveWidth(percent);
}
function resize(percent: number) {
  if (drag) return;
  const width = clampWidth(percent);
  sourceTable.value?.beginResize();
  sourceTable.value?.endResize(width);
  saveWidth(width);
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
  if (filters.value.author && !authors.value.some(a => a.handle === filters.value.author)) {
    options.push({ value: filters.value.author, label: filters.value.author });
  }
  for (const a of authors.value) {
    options.push({ value: a.handle, label: `${a.name} ${a.handle}` });
  }
  return options;
});
const favoriteAuthorOptions = computed(() => [
  { value: '', label: '全部作者' },
  ...authors.value.map(({ handle, name }) => ({ value: handle, label: name })),
]);
const heading = computed(
  () =>
    filters.value.day ||
    authors.value.find(a => a.handle === filters.value.author)?.name ||
    filters.value.author ||
    (short.value ? '全部推文' : '全部文章'),
);
const order = ref<{ sort: ArticleSort; descending: boolean }>({
  sort: 'published',
  descending: true,
});
const visible = computed(() =>
  [...filtered.value].sort((a, b) =>
    xFavorites.value
      ? compareArticles(a, b, 'published', true, null)
      : compareArticles(a, b, order.value.sort, order.value.descending, matches.value),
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
  if (!favorites.value) filters.value.status = '';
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

let resetYoutubeFavoriteFilters = true;
let resetBilibiliFavoriteFilters = true;
function selectFavoriteSource(source: FavoriteSource) {
  const alreadyInFavorites =
    favorites.value &&
    (view.value === 'library' || view.value === 'youtube' || view.value === 'bilibili');
  const switched = !alreadyInFavorites || source !== favoriteSource.value;
  if (!alreadyInFavorites) {
    resetYoutubeFavoriteFilters = true;
    resetBilibiliFavoriteFilters = true;
  }
  favoriteSource.value = source;
  if (source === 'youtube') {
    youtubeVideoNotice.value = '';
    youtube.selected.value = '';
    if (resetYoutubeFavoriteFilters) {
      youtube.resetFilters();
      resetYoutubeFavoriteFilters = false;
    }
    view.value = 'youtube';
    if (youtubeFavoriteCount.value === null) youtube.refresh();
  } else if (source === 'bilibili') {
    bilibiliVideoNotice.value = '';
    bilibili.selected.value = '';
    if (resetBilibiliFavoriteFilters) {
      bilibili.resetFilters();
      resetBilibiliFavoriteFilters = false;
    }
    view.value = 'bilibili';
    if (bilibili.favoriteCount.value === null) bilibili.refresh();
  } else {
    if (switched) {
      clearFilters();
      favoriteListOnly.value = false;
      resetPosition();
    }
    view.value = 'library';
    if (desktop && source === 'posts' && postsError.value) void refreshPosts();
  }
}
function openFavorites() {
  selectFavoriteSource(
    view.value === 'bilibili'
      ? 'bilibili'
      : view.value === 'youtube'
        ? 'youtube'
        : view.value === 'library'
          ? xTab.value
          : 'articles',
  );
}

function changeSort(key: ArticleSort) {
  order.value.descending = key !== order.value.sort || !order.value.descending;
  order.value.sort = key;
  resetPosition();
}
function resetPosition() {
  selected.value = '';
  expanded.value = false;
  grid.value?.scrollTo(0, 0);
  if (!xFavorites.value) sourceTable.value?.resetScroll();
}
watch(
  filters,
  () => {
    if (xFavorites.value) grid.value?.scrollTo(0, 0);
    else resetPosition();
  },
  { deep: true },
);
watch([visible, searching], () => {
  if (xFavorites.value && !searching.value && current.value) selected.value = current.value.id;
});
function selectBranch(key: 'day' | 'author', value: string) {
  const other = key === 'day' ? 'author' : 'day';
  const deselect =
    !favorites.value &&
    view.value === 'library' &&
    filters.value[key] === value &&
    !filters.value[other];
  favoriteSource.value = null;
  filters.value[other] = '';
  filters.value[key] = deselect ? '' : value;
  view.value = 'library';
}
function reset() {
  clearFilters();
  resetPosition();
}
function favoriteKey(row: LibraryRow) {
  return `${'post' in row ? 'post' : 'article'}:${row.id}`;
}
async function toggleFavorite(row: LibraryRow) {
  const key = favoriteKey(row);
  if (saving.value.has(key)) return;
  saving.value.add(key);
  saveError.value = '';
  const enabled = !row.favorite;
  const notifyRemoval = !enabled && xFavorites.value;
  try {
    if ('post' in row) {
      await setShortPostFavorite(row.id, enabled);
      const target = posts.value.find(post => post.id === row.id);
      if (target) target.favorite = enabled;
    } else {
      await setFavorite(row.id, enabled);
      const target = articles.value.find(article => article.id === row.id);
      if (target) target.favorite = enabled;
    }
    if (notifyRemoval) {
      clearTimeout(favoriteToastTimer);
      favoriteToast.value = true;
      favoriteToastTimer = setTimeout(() => (favoriteToast.value = false), 3200);
    }
    if (!current.value) expanded.value = false;
  } catch (e) {
    saveError.value = `个人收藏未保存：${e}`;
  } finally {
    saving.value.delete(key);
  }
}
async function refresh() {
  articlesLoading.value = true;
  articlesError.value = '';
  try {
    articles.value = await listArticles();
    if (!short.value && !xFavorites.value) reset();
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
const archiveBrowserWaiting = ref(false);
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
  favoriteSource.value = null;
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
  sourceTable.value?.reveal(id);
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
    const favorite = xFavorites.value;
    void nextTick(() => {
      if (favorite) grid.value?.querySelector('.x-current')?.scrollIntoView({ block: 'nearest' });
      else sourceTable.value?.reveal(row.id);
    });
  }
}
onMounted(() => {
  if (desktop) {
    void refresh();
    void refreshPosts();
    void loadWindowPreferences();
    youtube.refresh();
    bilibili.refresh();
  }
  window.addEventListener('keydown', keydown);
});
onUnmounted(() => {
  clearTimeout(noticeTimer);
  clearTimeout(favoriteToastTimer);
  if (drag?.frame !== undefined) cancelAnimationFrame(drag.frame);
  window.removeEventListener('keydown', keydown);
});
</script>

<template>
  <div
    class="workspace"
    :class="{
      desk: collectionLayout,
      'task-layout': view === 'tasks',
      'bilibili-layout':
        view === 'bilibili' ||
        (view === 'tasks' && bilibiliTaskPlatform) ||
        (view === 'follows' && bilibiliFollowPlatform),
    }"
  >
    <aside>
      <header>
        <img :src="logo" width="32" height="32" alt="" />
        <div>拾喵<small>个人内容工作台</small></div>
      </header>
      <nav class="scroll" aria-label="素材目录">
        <small>内容来源</small>
        <details open>
          <summary>
            <svg width="16" height="16" viewBox="0 0 24 24" aria-hidden="true">
              <path
                fill="currentColor"
                d="M18.901 1.153h3.68l-8.04 9.19L24 22.847h-7.406l-5.8-7.584-6.638 7.584H.474l8.6-9.83L0 1.154h7.594l5.243 6.932zM17.61 20.644h2.039L6.486 3.24H4.298z"
              />
            </svg>
            推特
          </summary>
          <button
            class="node"
            :aria-pressed="view === 'library' && !xFavorites && !filters.day && !filters.author"
            @click="openXLibrary"
          >
            全部文章 <span>{{ directoryCount(articles.length, posts.length) }}</span>
          </button>
          <details class="branch">
            <summary>按时间</summary>
            <button
              v-for="[day, count] in days"
              :key="day"
              class="node"
              :aria-pressed="view === 'library' && !xFavorites && filters.day === day"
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
              :aria-pressed="view === 'library' && !xFavorites && filters.author === a.handle"
              :title="`${a.name} ${a.handle}`"
              @click="selectBranch('author', a.handle)"
            >
              <span class="name">{{ a.name }}</span><span>{{
                directoryCount(a.count, postAuthors.get(a.handle))
              }}</span>
            </button>
          </details>
        </details>
        <details v-if="desktop" open>
          <summary>
            <svg width="16" height="16" viewBox="0 0 24 24" aria-hidden="true">
              <path
                fill="#ff0033"
                d="M23.5 6.2a3 3 0 0 0-2.1-2.1C19.5 3.6 12 3.6 12 3.6s-7.5 0-9.4.5A3 3 0 0 0 .5 6.2C0 8.1 0 12 0 12s0 3.9.5 5.8a3 3 0 0 0 2.1 2.1c1.9.5 9.4.5 9.4.5s7.5 0 9.4-.5a3 3 0 0 0 2.1-2.1C24 15.9 24 12 24 12s0-3.9-.5-5.8Z"
              />
              <path fill="white" d="M9.6 8.4v7.2l6.3-3.6z" />
            </svg>
            YouTube
          </summary>
          <button
            class="node"
            :aria-pressed="
              view === 'youtube' &&
              !youtubeFavorites &&
              !youtubeFilters.day &&
              !youtubeFilters.channelId &&
              youtubeFilters.followId === null
            "
            @click="openYoutubeLibrary()"
          >
            全部视频 <span>{{ youtubeCatalogReady ? youtubeCatalog.length : '—' }}</span>
          </button>
          <details class="branch">
            <summary>按时间</summary>
            <button
              v-for="[day, count] in youtubeDays"
              :key="day"
              class="node"
              :aria-pressed="view === 'youtube' && !youtubeFavorites && youtubeFilters.day === day"
              @click="openYoutubeLibrary('', day)"
            >
              {{ day }} <span>{{ count }}</span>
            </button>
          </details>
          <details class="branch">
            <summary>按作者</summary>
            <button
              v-for="channel in youtubeChannels"
              :key="channel.id"
              class="node"
              :aria-pressed="
                view === 'youtube' && !youtubeFavorites && youtubeFilters.channelId === channel.id
              "
              :title="channel.name"
              @click="openYoutubeLibrary(channel.id)"
            >
              <span>{{ channel.name }}</span><span>{{ channel.count }}</span>
            </button>
          </details>
        </details>
        <details v-if="desktop" open>
          <summary><BilibiliIcon /> B 站</summary>
          <button
            class="node"
            :aria-pressed="
              view === 'bilibili' &&
              !bilibiliFavorites &&
              !bilibiliFilters.day &&
              !bilibiliFilters.channelId
            "
            @click="openBilibiliLibrary()"
          >
            全部视频 <span>{{ bilibiliCatalogReady ? bilibiliCatalog.length : '—' }}</span>
          </button>
          <details class="branch">
            <summary>按时间</summary>
            <button
              v-for="[day, count] in bilibiliDays"
              :key="day"
              class="node"
              :aria-pressed="
                view === 'bilibili' && !bilibiliFavorites && bilibiliFilters.day === day
              "
              @click="openBilibiliLibrary('', day)"
            >
              {{ day }} <span>{{ count }}</span>
            </button>
          </details>
          <details class="branch">
            <summary>按作者</summary>
            <button
              v-for="channel in bilibiliChannels"
              :key="channel.id"
              class="node"
              :aria-pressed="
                view === 'bilibili' &&
                !bilibiliFavorites &&
                bilibiliFilters.channelId === channel.id
              "
              :title="channel.name"
              @click="openBilibiliLibrary(channel.id)"
            >
              <span>{{ channel.name }}</span><span>{{ channel.count }}</span>
            </button>
          </details>
        </details>
      </nav>
      <div class="side">
        <button
          class="node"
          :aria-pressed="
            (view === 'library' || view === 'youtube' || view === 'bilibili') && favorites
          "
          @click="openFavorites"
        >
          我的收藏 <span>{{ totalFavorites }}</span>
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
          采集任务
          <span :class="{ 'badge warn': taskBadge.includes('待处理') }">{{ taskBadge }}</span>
        </button>
        <button
          v-if="desktop"
          class="node"
          :aria-pressed="view === 'follows'"
          @click="view = 'follows'"
        >
          关注管理 <span>{{ followCount }}</span>
        </button>
        <button
          v-if="desktop"
          class="node"
          :aria-pressed="view === 'api'"
          :title="apiTitle"
          @click="view = 'api'"
        >
          接口服务
          <span v-if="apiStatus === 'failed'" class="warn">异常</span>
          <span v-else-if="harnessBadge" class="side-status">
            <i v-if="apiStatus === 'running'" class="status-dot" aria-hidden="true"></i>
            <span class="badge warn">{{ harnessBadge }}</span>
          </span>
          <span v-else :style="apiStatus === 'running' ? { color: '#16744c' } : {}">
            {{ { stopped: '已关闭', running: '运行中' }[apiStatus] }}
          </span>
        </button>
        <button
          v-if="desktop"
          class="node"
          :aria-pressed="view === 'settings'"
          :title="updateTitle"
          @click="view = 'settings'"
        >
          系统设置
          <span v-if="updateBadge" class="badge" :class="updateBadgeKind">{{ updateBadge }}</span>
        </button>
      </div>
    </aside>
    <div v-if="collectionLayout" class="mobile">
      <img :src="logo" alt="" />
      <button class="tab" :class="{ on: view === 'follows' }" @click="view = 'follows'">
        关注管理
      </button>
      <button class="tab" :class="{ on: view === 'tasks' }" @click="view = 'tasks'">
        采集任务
      </button>
      <button
        class="tab"
        :class="{ on: view === 'youtube' && !youtubeFavorites }"
        @click="openYoutubeLibrary()"
      >
        YouTube 素材库
      </button>
      <button
        class="tab"
        :class="{
          on: favorites && (view === 'library' || view === 'youtube' || view === 'bilibili'),
        }"
        @click="openFavorites"
      >
        我的收藏 {{ totalFavorites }}
      </button>
    </div>
    <BatchTasks
      v-if="desktop"
      class="task-page"
      v-show="view === 'tasks'"
      ref="tasks"
      :active="view === 'tasks'"
      :single-repair="!!repairing"
      @updated="updateBatchRows"
      @posts-changed="refreshPosts(true)"
      @youtube-changed="youtube.refresh"
      @bilibili-changed="bilibili.refresh"
      @platform-changed="bilibiliTaskPlatform = $event === 'bilibili'"
      @bilibili-collected="openBilibiliVideo"
      @youtube-collected="openYoutubeVideo"
      @article="showCollected"
      @collected="handleCollected"
      @repairing="batchRepairing = $event"
      @archive-browser-waiting="archiveBrowserWaiting = $event"
      @badge="taskBadge = $event"
    />
    <FollowManager
      v-if="desktop"
      v-show="view === 'follows'"
      :active="view === 'follows'"
      @count="followCount = $event"
      @view="viewAuthor"
      @collect="collectFollow"
      @collect-youtube="collectYoutube"
      @open-youtube-videos="openYoutubeVideos"
      @open-youtube-settings="openYoutubeSettings"
      @youtube-profile-changed="youtubeProfileChanged"
      @collect-bilibili="collectBilibili"
      @open-bilibili-videos="openBilibiliVideos"
      @open-bilibili-settings="openBilibiliSettings"
      @bilibili-profile-changed="bilibiliProfileChanged"
      @platform-changed="bilibiliFollowPlatform = $event === 'bilibili'"
    />
    <ApiServiceView
      v-if="desktop"
      v-show="view === 'api'"
      ref="apiServiceView"
      :active="view === 'api'"
      @status="apiStatus = $event"
      @harness="receiveHarness"
    />
    <HarnessUpdateDialog
      v-if="desktop"
      ref="harnessUpdateDialog"
      :refresh-harness="refreshHarness"
      @api="view = 'api'"
    />
    <SystemSettingsView
      v-if="desktop && view === 'settings'"
      :updates="updates"
      :ytd-updates="ytdUpdates"
      :window-preferences="windowPreferences"
      :window-busy="windowBusy"
      :window-error="windowError"
      @window-toggle="toggleWindowPreference"
    />
    <YoutubeLibrary
      v-if="desktop"
      :active="view === 'youtube'"
      :library="youtube"
      :video-notice="youtubeVideoNotice"
      :profile-revision="youtubeProfileRevision"
      @tasks="openYoutubeTasks"
    >
      <template #favorites>
        <FavoriteSources source="youtube" :counts="favoriteCounts" @select="selectFavoriteSource" />
      </template>
    </YoutubeLibrary>
    <BilibiliLibrary
      v-if="desktop"
      :active="view === 'bilibili'"
      :library="bilibili"
      :video-notice="bilibiliVideoNotice"
      :profile-revision="bilibiliProfileRevision"
      @tasks="openBilibiliTasks"
    >
      <template #favorites
        ><FavoriteSources source="bilibili" :counts="favoriteCounts" @select="selectFavoriteSource"
      /></template>
    </BilibiliLibrary>
    <main v-if="xFavorites" v-show="view === 'library'">
      <FavoriteSources :source="xTab" :counts="favoriteCounts" @select="selectFavoriteSource" />
      <div class="bar">
        <input
          id="x-search"
          ref="searchBox"
          v-model="filters.query"
          type="search"
          aria-label="搜索收藏内容"
          :placeholder="short ? '搜索推文、引用、作者' : '搜索标题、正文、作者'"
        />
        <SelectBox
          id="x-author"
          v-model="filters.author"
          class="author-filter"
          label="筛选作者"
          :options="favoriteAuthorOptions"
        />
        <button type="button" @click="clearFilters">重置</button>
        <button type="button" class="push" @click="favoriteListOnly = !favoriteListOnly">
          {{ favoriteListOnly ? '显示预览' : '仅列表' }}
        </button>
      </div>
      <div v-if="saveError" class="hint" role="alert">{{ saveError }}</div>
      <div id="x-favs" class="x-favs">
        <div v-if="error" class="empty" role="alert">
          {{ error }} <button type="button" class="link" @click="retryLibrary">重试</button>
        </div>
        <div v-else-if="loading" class="empty" role="status">正在打开素材库…</div>
        <div v-else-if="xFavoriteCount === 0" class="empty" role="status">
          {{ short ? '尚未收藏短文。' : '尚未收藏文章，点击标题旁的星标即可收藏。' }}
        </div>
        <div v-else-if="searching" class="empty" role="status">检索中…</div>
        <div v-else-if="searchError" class="empty" role="alert">
          {{ searchError }}
          <button type="button" class="link" @click="clearFilters">清空筛选</button>
        </div>
        <div v-else-if="!visible.length" class="empty" role="status">
          {{ short ? '没有符合条件的收藏短文。' : '没有符合条件的收藏文章。'
          }}<button type="button" class="link" @click="clearFilters">清空筛选</button>
        </div>
        <template v-else>
          <section ref="grid" class="scroll" :aria-label="short ? '推文列表' : '文章列表'">
            <table :class="{ 'short-fav': short }">
              <thead>
                <tr>
                  <th>{{ short ? '推文' : '文章标题' }}</th>
                  <th>作者</th>
                  <th aria-sort="descending">发布时间 ↓</th>
                </tr>
              </thead>
              <tbody>
                <tr
                  v-for="row in visible"
                  :key="`${xTab}:${row.id}`"
                  :class="{ 'x-current': row.id === current?.id }"
                  @click="selected = row.id"
                >
                  <td v-if="'post' in row">
                    <div class="post-line">
                      <FavoriteButton
                        in-favorites
                        :saved="row.favorite"
                        :busy="saving.has(favoriteKey(row))"
                        :description="`${row.author} 的短文`"
                        @toggle="toggleFavorite(row)"
                      />
                      <button
                        type="button"
                        class="plain post-select"
                        :aria-current="row.id === current?.id ? 'true' : undefined"
                        :aria-label="
                          row.post.content.text || row.post.quotes.length
                            ? undefined
                            : `${row.author} 的短文`
                        "
                        @click.stop="selected = row.id"
                      >
                        <span class="post-excerpt">{{ row.post.content.text }}</span>
                        <span v-if="row.post.quotes[0]" class="post-quote">
                          <strong>{{
                            `引用 · ${row.post.quotes[0].author.name} ${displayHandle(row.post.quotes[0].author.handle)}`
                          }}</strong>
                          <span>{{ row.post.quotes[0].text }}</span>
                        </span>
                      </button>
                    </div>
                  </td>
                  <td v-else>
                    <FavoriteButton
                      in-favorites
                      :saved="row.favorite"
                      :busy="saving.has(favoriteKey(row))"
                      :description="row.title"
                      @toggle="toggleFavorite(row)"
                    /><button
                      type="button"
                      class="plain x-title"
                      :aria-current="row.id === current?.id ? 'true' : undefined"
                      @click.stop="selected = row.id"
                    >
                      {{ row.title }}
                    </button>
                  </td>
                  <td :title="row.handle">{{ row.author }}</td>
                  <td :title="row.published ?? '时间未知'">
                    {{ row.published?.slice(5, 16).replace('T', ' ') ?? '未知' }}
                  </td>
                </tr>
              </tbody>
            </table>
          </section>
          <template v-if="!favoriteListOnly && view === 'library'">
            <ShortPostReader
              v-if="postCurrent"
              :key="postCurrent.id"
              :post="postCurrent.post"
              :published="postCurrent.published"
              :saving="saving.has(favoriteKey(postCurrent))"
              in-favorites
              @favorite="toggleFavorite(postCurrent)"
            />
            <FavoriteArticleReader
              v-else-if="articleCurrent"
              :key="articleCurrent.id"
              :row="articleCurrent"
              :saving="saving.has(favoriteKey(articleCurrent))"
              @favorite="toggleFavorite(articleCurrent)"
            />
          </template>
        </template>
      </div>
      <div class="toast" role="status">{{ favoriteToast ? '已取消收藏' : '' }}</div>
    </main>
    <main v-else v-show="view === 'library'">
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
              :placeholder="
                short ? '搜索推文、引用、作者、转发者' : '搜索标题、正文、作者（支持拼音）'
              "
              :title="
                short
                  ? '搜索推文、引用、作者、转发者 · Ctrl+F'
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
          :waiting="archiveBrowserWaiting"
          :title="repairing.title"
          :progress="repairing.progress"
        />
        <div v-else-if="!short && archiveBrowserWaiting" class="media-result" role="status">
          等待浏览器使用权
        </div>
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
          <div v-if="saveError" class="notice" role="alert">
            {{ saveError }} <button @click="saveError = ''">关闭</button>
          </div>
          <div ref="panes" class="panes">
            <XSourceTable
              ref="sourceTable"
              :active="view === 'library' && !expanded"
              :full="listOnly || !current"
              :width="listPercent"
              :rows="visible"
              :short="short"
              :current-id="current?.id"
              :order="order"
              :status="filters.status"
              :matches="matches"
              :saving="saving"
              :searching="searching"
              :search-error="searchError"
              @select="selectRow"
              @sort="changeSort"
              @favorite="toggleFavorite"
              @reset="reset"
            />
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
              @pointerup="finishResize"
              @pointercancel="finishResize"
              @lostpointercapture="finishResize"
              @keydown.left.prevent="resize(listPercent - 2)"
              @keydown.right.prevent="resize(listPercent + 2)"
              @dblclick="resize(45)"
            />
            <Reader
              v-if="articleCurrent && !listOnly"
              :active="view === 'library'"
              :row="articleCurrent"
              :hit="matches?.get(articleCurrent.id)"
              :expanded="expanded"
              :saving="saving.has(favoriteKey(articleCurrent))"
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
              :saving="saving.has(favoriteKey(postCurrent))"
              @favorite="toggleFavorite(postCurrent)"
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
    <YoutubePlayback
      v-if="youtubePlayback"
      :key="youtubePlayback.id"
      :session="youtubePlayback"
      :anchor="inlineYoutubePlayback ? youtubeAnchor : undefined"
      :floating="!inlineYoutubePlayback || youtubeAnchor?.id !== youtubePlayback.id"
      @restore="restoreYoutubePlayback"
      @stop="playback.stop"
    />
  </div>
</template>

<style>
@import './workspace.css';
@import './collection-layout.css';
@import './bilibili.css';
</style>
