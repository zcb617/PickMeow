<script setup lang="ts">
import XReplies from './XReplies.vue';
import { computed, onMounted, onUnmounted, ref, watch } from 'vue';
import {
  articleVersions,
  getArticle,
  getArticleVersion,
  metricHistory,
  openSource,
  resyncArticle,
  syncMetrics,
  type Article,
  type ArticleVersion,
  type MetricHistory as History,
  type Row,
  type SearchHit,
} from '../api/library';
import MetricHistory from './MetricHistory.vue';
import FavoriteButton from './FavoriteButton.vue';
import HighlightedText from './HighlightedText.vue';
import LocalImage from './LocalImage.vue';
import ArticleText from './ArticleText.vue';
import ArticleVideo from './ArticleVideo.vue';
import { formatArticleMetric } from './articleView';

const props = defineProps<{
  active: boolean;
  row: Row;
  hit?: SearchHit;
  expanded: boolean;
  saving: boolean;
  repairing: string;
  batchRepairing: boolean;
  refreshArticles: () => Promise<void>;
}>();
const emit = defineEmits<{ toggle: []; favorite: []; repair: [] }>();

const history = ref<History>();
const syncing = ref('');
const replyRevision = ref(0);
const metricError = ref('');
let metricRequest = 0;

const versions = ref<ArticleVersion[]>([]);
const selectedVersionId = ref<number>();
const historyOpen = ref(false);
const versionsError = ref('');
const resyncing = ref('');
const resyncNotice = ref('');
const resyncError = ref('');

const detail = ref<Article>();
const error = ref('');
const scroller = ref<HTMLElement>();
const sourceError = ref('');
const sourceBusy = ref(false);
let articleRequest = 0;

const activeVersion = computed(
  () =>
    versions.value.find(v => v.versionId === selectedVersionId.value) ??
    versions.value.find(v => v.isLatest) ??
    versions.value[0],
);
const viewingLatest = computed(() => !activeVersion.value || activeVersion.value.isLatest);
const versionCount = computed(() => Math.max(versions.value.length, 1));
const activeState = computed(() => activeVersion.value?.state ?? props.row.state);
const activeMissing = computed(() => activeVersion.value?.missing ?? props.row.missing);
const activeManaged = computed(() => activeVersion.value?.managed ?? props.row.managed);
const displayTitle = computed(() => detail.value?.title ?? props.row.title);
const titleSpans = computed(() => (viewingLatest.value ? props.hit?.title : undefined));
const busy = computed(
  () => !!syncing.value || !!resyncing.value || !!props.repairing || props.batchRepairing,
);

function formatStamp(ms: number | null | undefined) {
  if (ms == null) return '首次拉取时间未知';
  const d = new Date(ms);
  const [y, m, day, h, min, s] = [
    d.getFullYear(),
    d.getMonth() + 1,
    d.getDate(),
    d.getHours(),
    d.getMinutes(),
    d.getSeconds(),
  ].map(n => String(n).padStart(2, '0'));
  return `${y}-${m}-${day} ${h}:${min}:${s}`;
}

async function loadMetrics(id: string) {
  const req = ++metricRequest;
  metricError.value = '';
  try {
    const result = await metricHistory(id);
    if (req === metricRequest && props.row.id === id) history.value = result;
  } catch (e) {
    if (req === metricRequest && props.row.id === id) metricError.value = `读取互动历史失败：${e}`;
  }
}

async function loadArticleAndVersions(id: string, resetSelection: boolean) {
  const req = ++articleRequest;
  if (resetSelection) {
    historyOpen.value = false;
    selectedVersionId.value = undefined;
    versions.value = [];
    detail.value = undefined;
    sourceError.value = '';
    resyncNotice.value = '';
    resyncError.value = '';
    versionsError.value = '';
    scroller.value?.scrollTo(0, 0);
  }
  error.value = '';
  const targetVersion = resetSelection ? undefined : selectedVersionId.value;
  const [versionsResult, detailResult] = await Promise.allSettled([
    articleVersions(id),
    targetVersion != null && !viewingLatest.value
      ? getArticleVersion(id, targetVersion)
      : getArticle(id),
  ]);
  if (req !== articleRequest || props.row.id !== id) return;
  if (versionsResult.status === 'fulfilled') {
    versionsError.value = '';
    versions.value = versionsResult.value;
    if (
      resetSelection ||
      !versionsResult.value.some(v => v.versionId === selectedVersionId.value)
    ) {
      selectedVersionId.value =
        versionsResult.value.find(v => v.isLatest)?.versionId ?? versionsResult.value[0]?.versionId;
    }
  } else {
    versionsError.value = `读取文章历史失败：${versionsResult.reason}`;
  }
  if (detailResult.status === 'fulfilled') {
    detail.value = detailResult.value;
  } else {
    error.value = String(detailResult.reason);
  }
}

watch(
  () => props.row.id,
  (id, oldId) => {
    if (id !== oldId) history.value = undefined;
    void loadMetrics(id);
    void loadArticleAndVersions(id, true);
  },
  { immediate: true },
);

watch(
  [() => props.row.missing, () => props.row.title, () => props.row.state],
  async ([missing, title, state], [oldMissing, oldTitle, oldState]) => {
    if (missing === oldMissing && title === oldTitle && state === oldState) return;
    const id = props.row.id;
    if (viewingLatest.value) {
      void loadArticleAndVersions(id, false);
    } else {
      const req = articleRequest;
      try {
        const list = await articleVersions(id);
        if (req === articleRequest && props.row.id === id) versions.value = list;
      } catch {
        // Keep currently viewed historical version intact.
      }
    }
  },
);

async function selectVersion(versionId: number) {
  historyOpen.value = false;
  if (selectedVersionId.value === versionId && detail.value?.id === props.row.id) return;
  const id = props.row.id;
  const req = ++articleRequest;
  selectedVersionId.value = versionId;
  detail.value = undefined;
  resyncNotice.value = '';
  resyncError.value = '';
  error.value = '';
  try {
    const data = await getArticleVersion(id, versionId);
    if (req === articleRequest && props.row.id === id) {
      detail.value = data;
      scroller.value?.scrollTo(0, 0);
    }
  } catch (err) {
    if (req === articleRequest && props.row.id === id) error.value = String(err);
  }
}

function backToLatest() {
  const latest = versions.value.find(v => v.isLatest) ?? versions.value[0];
  if (latest) void selectVersion(latest.versionId);
}

async function sync() {
  if (busy.value) return;
  historyOpen.value = false;
  const id = props.row.id;
  syncing.value = id;
  metricError.value = '';
  try {
    const result = await syncMetrics(id);
    if (props.row.id === id) {
      metricRequest++;
      replyRevision.value++;
      history.value = result;
    }
    void props.refreshArticles();
  } catch (e) {
    if (props.row.id === id) metricError.value = `同步互动失败：${e}`;
  } finally {
    syncing.value = '';
  }
}

async function resync() {
  if (busy.value) return;
  historyOpen.value = false;
  const id = props.row.id;
  resyncing.value = id;
  resyncNotice.value = '';
  resyncError.value = '';
  try {
    const result = await resyncArticle(id);
    if (props.row.id === id) {
      articleRequest++;
      versions.value = result.versions;
      selectedVersionId.value = result.versionId;
      detail.value = result.article;
      error.value = '';
      resyncNotice.value = result.missing.length
        ? `重新同步成功，已保存新版本（缺 ${result.missing.length} 项媒体）。之前的版本仍可查看。`
        : '重新同步成功，已保存新版本。之前的版本仍可查看。';
    }
    void props.refreshArticles();
  } catch (e) {
    if (props.row.id === id) resyncError.value = `重新同步失败：${e}`;
  } finally {
    resyncing.value = '';
  }
}

async function openOriginal() {
  const id = props.row.id;
  sourceError.value = '';
  sourceBusy.value = true;
  try {
    await openSource(id);
  } catch (e) {
    if (props.row.id === id) sourceError.value = `无法打开原帖：${e}`;
  } finally {
    sourceBusy.value = false;
  }
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === 'Escape' && historyOpen.value && !document.fullscreenElement) {
    historyOpen.value = false;
    event.stopImmediatePropagation();
  }
}
onMounted(() => window.addEventListener('keydown', onKeydown, true));
onUnmounted(() => window.removeEventListener('keydown', onKeydown, true));
</script>

<template>
  <section class="reader" aria-label="文章预览">
    <div class="byline">
      <strong><HighlightedText :text="row.author" :spans="hit?.author" /></strong>
      <HighlightedText :text="row.handle" :spans="hit?.handle" />
      <span>{{ row.published?.replace('T', ' ') ?? '发布时间未知' }}</span>
      <template v-if="!viewingLatest">
        <span v-if="activeMissing" class="warn"
          >历史版本缺 {{ activeMissing }} 项媒体（旧版只读）</span
        >
        <span v-else>历史版本只读</span>
      </template>
      <template v-else-if="activeMissing">
        <span class="warn"
          >{{ activeState === 'full' ? '部分成功 · ' : '' }}缺 {{ activeMissing }} 项媒体</span
        >
        <button
          v-if="activeManaged && activeState === 'full'"
          :disabled="busy"
          @click="$emit('repair')"
        >
          {{ repairing === row.id ? '补采中…' : '补采缺失媒体' }}
        </button>
        <span v-else-if="!activeManaged">外部归档只读</span>
      </template>
      <span v-else-if="activeManaged && activeState === 'full'">采集成功</span>
      <button :disabled="busy" @click="sync">
        {{ syncing === row.id ? '同步中…' : '同步互动' }}
      </button>
      <button :disabled="busy" @click="resync">
        {{ resyncing === row.id ? '重新同步中…' : '重新同步' }}
      </button>
      <button
        class="history-toggle"
        :aria-expanded="historyOpen"
        aria-controls="article-version-menu"
        @click="historyOpen = !historyOpen"
      >
        历史 ({{ versionCount }})
      </button>
      <div class="actions">
        <FavoriteButton label :saved="row.favorite" :busy="saving" @toggle="$emit('favorite')" />
        <button @click="$emit('toggle')">{{ expanded ? '返回列表' : '展开阅读' }}</button>
      </div>
    </div>
    <div v-if="historyOpen" id="article-version-menu" class="version-menu" aria-label="文章历史">
      <template v-if="versions.length">
        <button
          v-for="v in versions"
          :key="v.versionId"
          type="button"
          class="version-item"
          :aria-current="v.versionId === activeVersion?.versionId ? 'true' : undefined"
          @click="selectVersion(v.versionId)"
        >
          <span>{{ formatStamp(v.collectedMs) }}</span>
          <span v-if="v.isLatest" class="badge">最新</span>
          <span v-if="v.missing" class="warn">缺 {{ v.missing }} 项媒体</span>
          <small v-if="v.versionId === activeVersion?.versionId">✓ 正在查看</small>
        </button>
      </template>
      <span v-else class="version-empty">{{ versionsError || '暂无版本记录' }}</span>
    </div>
    <div ref="scroller" class="page" tabindex="0">
      <article v-if="detail" :key="`${detail.id}-${activeVersion?.versionId ?? 'latest'}`">
        <div v-if="resyncNotice" class="resync-note" role="status">{{ resyncNotice }}</div>
        <div v-if="resyncError" class="notice" role="alert">{{ resyncError }}</div>
        <div v-if="versionsError && !historyOpen" class="notice" role="status">
          {{ versionsError }}
        </div>
        <div v-if="versions.length" class="version-stamp">
          <b :class="{ historical: !viewingLatest }">{{
            viewingLatest ? '最新版本' : '历史版本'
          }}</b>
          <span>{{
            activeVersion?.collectedMs == null
              ? '首次拉取时间未知'
              : `拉取于 ${formatStamp(activeVersion.collectedMs)}`
          }}</span>
          <button v-if="!viewingLatest" class="back-latest" @click="backToLatest">回到最新</button>
        </div>
        <h1><HighlightedText :text="displayTitle" :spans="titleSpans" /></h1>
        <MetricHistory v-if="history" :history="history" />
        <div v-else class="metrics">
          <span>浏览 {{ formatArticleMetric(row.views) }}</span>
          <span>点赞 {{ formatArticleMetric(row.likes) }}</span>
          <span>公开收藏 {{ formatArticleMetric(row.bookmarks) }}</span>
          <span>回复 {{ formatArticleMetric(row.replies) }}</span>
          <span>转发 {{ formatArticleMetric(row.reposts) }}</span>
        </div>
        <div v-if="metricError" class="notice" role="status">{{ metricError }}</div>
        <button
          class="source"
          :disabled="sourceBusy"
          title="在系统浏览器中打开原帖"
          @click="openOriginal"
        >
          {{ detail.url }} ↗
        </button>
        <div v-if="sourceError" class="notice" role="alert">{{ sourceError }}</div>
        <div v-if="error" class="notice" role="alert">刷新文章失败：{{ error }}</div>
        <LocalImage
          :key="`cover-${detail.id}-${activeVersion?.versionId ?? 'latest'}-${activeMissing}`"
          :id="detail.id"
          :version-id="activeVersion?.versionId"
          position="cover"
        />
        <div v-if="activeState === 'unverified'" class="notice">正文末尾未核实</div>
        <div v-if="activeState === 'excerpt'" class="notice">仅摘录 · 本地未保存全文</div>
        <template v-for="(block, idx) in detail.blocks" :key="idx">
          <ArticleText v-if="block.kind === 'text' && block.format?.length" :lines="block.format" />
          <p v-else-if="block.kind === 'text'">{{ block.text }}</p>
          <div v-else-if="block.kind === 'image' && block.missing" class="notice">
            图片 · {{ block.missing }}
          </div>
          <LocalImage
            v-else-if="block.kind === 'image'"
            :key="`img-${detail.id}-${activeVersion?.versionId ?? 'latest'}-${idx}`"
            :id="detail.id"
            :version-id="activeVersion?.versionId"
            :position="idx"
          />
          <ArticleVideo
            v-else-if="block.kind === 'video' && active"
            :key="`video-${detail.id}-${activeVersion?.versionId ?? 'latest'}-${idx}-${block.missing === null}-${block.onlineVideoUrl ?? ''}`"
            :id="detail.id"
            :version-id="activeVersion?.versionId"
            :position="idx"
            :missing="block.missing"
            :online-video-url="block.onlineVideoUrl"
            :source-busy="sourceBusy"
            @open-original="openOriginal"
          />
        </template>
        <details v-if="detail.excerpt" :open="activeState === 'excerpt'">
          <summary>采集摘录</summary>
          <p>{{ detail.excerpt }}</p>
        </details>
        <XReplies :key="replyRevision" :id="detail.id" />
      </article>
      <p v-else>{{ error || '正在读取正文…' }}</p>
    </div>
  </section>
</template>

<style scoped>
.reader {
  display: flex;
  flex-direction: column;
  flex: 1;
  min-height: 0;
  min-width: 0;
}
.byline {
  flex-shrink: 0;
  display: flex;
  flex-wrap: wrap;
  overflow-wrap: anywhere;
  gap: 4px 8px;
  align-items: center;
  padding: 6px var(--page-gutter);
  border-bottom: 1px solid var(--line);
  color: var(--muted);
  font-size: 12px;
}
strong {
  color: var(--text);
}
.actions {
  display: flex;
  gap: 6px;
  margin-left: auto;
}
.history-toggle {
  position: relative;
  padding-right: 22px;
}
.history-toggle::after {
  content: '';
  position: absolute;
  right: 8px;
  top: 50%;
  width: 5px;
  height: 5px;
  margin-top: -4px;
  border-right: 1.5px solid var(--muted);
  border-bottom: 1.5px solid var(--muted);
  transform: rotate(45deg);
  pointer-events: none;
}
.history-toggle[aria-expanded='true'] {
  color: var(--accent);
  background: #eef5fe;
  border-color: #90afd1;
}
.history-toggle[aria-expanded='true']::after {
  margin-top: -1px;
  border-color: var(--accent);
  transform: rotate(225deg);
}
.version-menu {
  flex-shrink: 0;
  max-height: 168px;
  overflow-y: auto;
  padding: 4px 12px;
  background: #fbfcfe;
  border-bottom: 1px solid var(--line);
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.version-item {
  border: none;
  background: transparent;
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  width: 100%;
  text-align: left;
  padding: 5px 8px;
  border-radius: 4px;
  font-variant-numeric: tabular-nums;
}
.version-item:hover {
  background: #eef4fb;
}
.version-item[aria-current='true'] {
  background: #e5eef9;
  color: var(--accent);
}
.version-item .badge {
  color: var(--accent);
  background: #eaf3fe;
  padding: 0 5px;
  border-radius: 3px;
  font-size: 11px;
}
.version-item small {
  margin-left: auto;
  background: transparent;
  color: var(--accent);
  padding: 0;
}
.version-empty {
  color: var(--muted);
  font-size: 12px;
  padding: 6px 8px;
}
.version-stamp {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  color: var(--muted);
  font-size: 12px;
  margin: 2px 0 4px;
  font-variant-numeric: tabular-nums;
}
.version-stamp b {
  font-weight: 500;
  color: var(--accent);
  background: #eaf3fe;
  padding: 1px 6px;
  border-radius: 3px;
}
.version-stamp b.historical {
  color: #8c5a17;
  background: #fdf2df;
}
.back-latest {
  border: none;
  background: none;
  color: var(--accent);
  padding: 0 3px;
}
.back-latest:hover {
  background: none;
  text-decoration: underline;
}
.resync-note {
  padding: 7px 10px;
  margin: 0 0 8px;
  color: var(--accent);
  background: #eef4fb;
  border-radius: 4px;
  font-size: 12px;
}
.page {
  overflow-y: auto;
  padding: 12px 24px 60px;
  overflow-wrap: anywhere;
}
article {
  max-width: 820px;
  margin: auto;
}
h1 {
  margin: 4px 0;
  font-size: 19px;
  line-height: 1.55;
}
.metrics {
  display: flex;
  flex-wrap: wrap;
  gap: 2px 12px;
  color: var(--muted);
  font-size: 12px;
  margin: 6px 0;
}
.source {
  border: none;
  background: none;
  color: var(--accent);
  padding: 0;
  text-align: left;
  overflow-wrap: anywhere;
  margin-bottom: 12px;
}
.source:hover {
  text-decoration: underline;
}
p {
  font-size: 15px;
  line-height: 1.9;
  white-space: pre-wrap;
}
summary {
  cursor: pointer;
  color: var(--muted);
}
</style>
