<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue';
import { listFollows, youtubeAvatars, type Follow } from '../api/accounts';
import type { YoutubeVideo } from '../api/youtube';
import SelectBox from '../SelectBox.vue';
import HighlightedText from './HighlightedText.vue';
import { useYoutubeGrid } from './useYoutubeGrid';
import YoutubeVideoCover from './YoutubeVideoCover.vue';
import YoutubeVideoReader from './YoutubeVideoReader.vue';
import { type useYoutubeLibrary, type YoutubeVideoSort } from './useYoutubeLibrary';
import YoutubeChannelAvatar from './YoutubeChannelAvatar.vue';
import { formatYoutubeCount } from './youtubeVideoView';

const props = defineProps<{
  library: ReturnType<typeof useYoutubeLibrary>;
  active: boolean;
  videoNotice: string;
  profileRevision: number;
}>();
const emit = defineEmits<{ tasks: [] }>();
const {
  channels,
  days,
  error,
  favoriteCount,
  favoriteCountError,
  favoriteError,
  favoritesOnly,
  filters,
  loading,
  refresh,
  resetFilters,
  saving,
  selected,
  toggleFavorite,
  videos,
} = props.library;
const gallery = ref<HTMLElement>();
const search = ref<HTMLInputElement>();

const follows = ref<Follow[]>([]);
const followsError = ref('');
const toast = ref('');
let followsRequest = 0;
let toastTimer: ReturnType<typeof setTimeout> | undefined;
// Lay out just the first viewport from the sidebar catalog before the first visit.
// Later, keep inactive views hidden without resizing the saved reading position.
const visited = ref(props.active);
const preparing = computed(() => !visited.value && !props.active && videos.value.length > 0);
const { range, tiles, remember, restore, reset, onScroll } = useYoutubeGrid(
  gallery,
  videos,
  () => props.active || preparing.value,
);
const sorts: { value: YoutubeVideoSort; label: string }[] = [
  { value: 'published', label: '最新发布' },
  { value: 'views', label: '最多观看' },
  { value: 'likes', label: '最多点赞' },
  { value: 'comments', label: '最多评论' },
];
const archivedChannelOptions = computed(() => {
  const id = filters.value.channelId;
  if (!id || channels.value.some(channel => channel.id === id)) return channels.value;
  return [...channels.value, { id, name: id, count: 0 }];
});
const unarchivedFollows = computed(() => {
  const archived = new Set(archivedChannelOptions.value.map(channel => channel.id));
  return follows.value.filter(
    follow => !follow.youtubeArchiveId || !archived.has(follow.youtubeArchiveId),
  );
});
const followValue = (id: number) => `follow:${id}`;
const channelOptions = computed(() => [
  { value: '', label: '全部频道' },
  ...unarchivedFollows.value.map(({ id, name }) => ({ value: followValue(id), label: name })),
  ...archivedChannelOptions.value.map(({ id, name }) => ({ value: id, label: name })),
]);
const dayOptions = computed(() => [
  { value: '', label: '全部日期' },
  ...days.value.map(([day]) => ({ value: day, label: day })),
]);
const channelSelection = computed({
  get() {
    const { channelId, followId } = filters.value;
    if (followId == null) return channelId;
    const linked = follows.value.find(row => row.id === followId)?.youtubeArchiveId;
    return linked && channels.value.some(channel => channel.id === linked)
      ? linked
      : followValue(followId);
  },
  set(value) {
    const follow = follows.value.find(row => followValue(row.id) === value);
    filters.value.followId = follow?.id ?? null;
    filters.value.channelId = follow ? '' : value;
  },
});
const avatars = ref<Record<string, string>>({});

async function refreshFollows() {
  const request = ++followsRequest;
  followsError.value = '';
  try {
    const [rows, localAvatars] = await Promise.all([listFollows(), youtubeAvatars()]);
    if (request !== followsRequest) return;
    follows.value = rows.filter(row => row.platform === 'youtube');
    avatars.value = localAvatars;
  } catch (e) {
    if (request === followsRequest) followsError.value = `无法筛选视频：${e}`;
  }
}
function retry() {
  refresh();
  if (followsError.value) void refreshFollows();
}
function notify(message: string) {
  clearTimeout(toastTimer);
  toast.value = message;
  toastTimer = setTimeout(() => (toast.value = ''), 3200);
}
async function saveFavorite(video: YoutubeVideo) {
  const enabled = await toggleFavorite(video);
  if (enabled != null) notify(enabled ? '已加入我的收藏' : '已取消收藏');
}
function metricsChanged(synced: boolean) {
  refresh();
  if (synced) notify('已同步，逐字稿未改变');
}

watch(
  [() => props.active, () => props.profileRevision],
  ([active]) => {
    if (active) {
      visited.value = true;
      void refreshFollows();
    }
  },
  { immediate: true },
);
function openVideo(id: string) {
  remember(id);
  selected.value = id;
}
watch(filters, reset, { deep: true });
async function back() {
  const id = selected.value;
  restore(id);
  selected.value = '';
  await nextTick();
  if (!gallery.value) return;
  const origin = gallery.value.querySelector<HTMLButtonElement>(
    `[data-video-id="${CSS.escape(id)}"]`,
  );
  (origin ?? search.value)?.focus({ preventScroll: true });
}
function keydown(event: KeyboardEvent) {
  if (
    !props.active ||
    event.defaultPrevented ||
    event.isComposing ||
    document.querySelector('dialog[open]')
  )
    return;
  if (event.key === 'Escape' && selected.value) {
    event.preventDefault();
    void back();
  }
}
onMounted(() => window.addEventListener('keydown', keydown));
onUnmounted(() => {
  followsRequest++;
  clearTimeout(toastTimer);
  window.removeEventListener('keydown', keydown);
});
</script>

<template>
  <main
    v-show="active || preparing"
    class="youtube-library"
    :class="{ preparing }"
    :inert="preparing"
    aria-label="YouTube 素材库"
  >
    <YoutubeVideoReader
      v-if="selected"
      :id="selected"
      :key="selected + ':' + profileRevision"
      :avatars="avatars"
      :keyword="filters.keyword"
      :search-hit="videos.find(video => video.id === selected)"
      :notice="videoNotice"
      :favorites-only="favoritesOnly"
      :saving="saving.has(selected)"
      :favorite-error="favoriteError"
      @favorite="saveFavorite"
      @back="back"
      @metrics-changed="metricsChanged"
    />
    <template v-else>
      <slot v-if="favoritesOnly" name="favorites" />
      <header class="vidhead">
        <b v-if="!favoritesOnly"
          ><svg viewBox="0 0 28 20" width="22" height="16" aria-hidden="true">
            <rect width="28" height="20" rx="6" fill="#f03" />
            <path fill="white" d="M11 5.5v9l8-4.5z" /></svg
          >YouTube</b
        >
        <label class="find">
          <input
            ref="search"
            id="search"
            v-model="filters.keyword"
            type="search"
            :aria-label="favoritesOnly ? '搜索收藏视频' : '搜索本地视频素材'"
            placeholder="搜索标题、频道（支持拼音）"
            aria-keyshortcuts="Control+F Meta+F"
          />
          <svg
            viewBox="0 0 24 24"
            width="19"
            height="19"
            fill="none"
            stroke="currentColor"
            stroke-width="2"
            aria-hidden="true"
          >
            <circle cx="10" cy="10" r="7" />
            <path d="M15 15l6 6" />
          </svg>
        </label>
        <button v-if="!favoritesOnly" type="button" class="plain" @click="emit('tasks')">
          采集任务
        </button>
      </header>
      <div class="videofilters">
        <button
          v-for="sort in sorts"
          :key="sort.value"
          type="button"
          class="tab"
          :class="{ on: filters.sort === sort.value }"
          :aria-pressed="filters.sort === sort.value"
          @click="filters.sort = sort.value"
        >
          {{ sort.label }}
        </button>
        <SelectBox
          id="author"
          v-model="channelSelection"
          label="按频道筛选"
          :options="channelOptions"
          align="right"
        />
        <SelectBox
          id="day"
          v-model="filters.day"
          label="发布日期"
          :options="dayOptions"
          align="right"
        />
        <button type="button" class="plain" @click="resetFilters()">重置</button>
      </div>
      <div v-if="favoriteError" class="hint" role="alert">{{ favoriteError }}</div>
      <div
        v-if="error || (favoritesOnly && favoriteCountError) || followsError"
        class="hint"
        role="alert"
      >
        {{ error || (favoritesOnly && favoriteCountError) || followsError }}
        <button class="link" type="button" @click="retry">重试</button>
      </div>
      <section
        ref="gallery"
        class="scroll gallery"
        aria-label="视频素材"
        :aria-busy="loading"
        @scroll.passive="onScroll"
      >
        <div
          v-if="range.above"
          class="grid-space"
          aria-hidden="true"
          :style="{ height: range.above + 'px' }"
        />
        <div v-for="video in tiles" :key="video.id" class="tile">
          <button
            class="open-video"
            type="button"
            :data-video-id="video.id"
            :aria-label="`阅读逐字稿：${video.title}`"
            @click="openVideo(video.id)"
          >
            <span v-if="preparing" class="cover" aria-hidden="true" />
            <YoutubeVideoCover
              v-else
              :id="video.id"
              :has-cover="video.hasCover"
              :duration-ms="video.durationMs"
            />
            <span class="meta">
              <YoutubeChannelAvatar :video="video" :src="avatars[video.channelId]" />
              <span>
                <b><HighlightedText :text="video.title" :spans="video.titleSpans" /></b>
                <span class="by channel-line">
                  <span
                    ><HighlightedText :text="video.channelName" :spans="video.channelSpans"
                  /></span>
                  <small>{{
                    `赞 ${formatYoutubeCount(video.metrics.likes?.count)} · 评论 ${formatYoutubeCount(video.metrics.comments?.count)}`
                  }}</small>
                </span>
                <span class="by">{{
                  `${formatYoutubeCount(video.metrics.views?.count)} 次观看 · ${video.publishedDate} 发布`
                }}</span>
              </span>
            </span>
          </button>
          <button
            class="star"
            :class="{ on: video.favorite }"
            type="button"
            :aria-pressed="video.favorite"
            :title="video.favorite ? '取消收藏' : '收藏'"
            :aria-label="`${video.favorite ? '取消收藏' : '收藏'} ${video.title}`"
            :disabled="saving.has(video.id)"
            @click="saveFavorite(video)"
          >
            {{ video.favorite ? '★' : '☆' }}
          </button>
        </div>
        <div
          v-if="range.below"
          class="grid-space"
          aria-hidden="true"
          :style="{ height: range.below + 'px' }"
        />
        <div v-if="!videos.length && !error" class="empty" role="status">
          <template v-if="loading">正在读取视频素材…</template>
          <template v-else-if="favoritesOnly && favoriteCount === 0">
            尚未收藏视频，点击视频标题旁的星标即可收藏。
          </template>
          <template v-else>
            {{ favoritesOnly ? '没有匹配的收藏视频' : '没有匹配的视频' }}<br />
            <button class="link" type="button" @click="resetFilters()">清除筛选</button>
          </template>
        </div>
      </section>
    </template>
    <div class="toast" role="status">{{ toast }}</div>
  </main>
</template>
