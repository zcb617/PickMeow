<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue';
import { bilibiliAvatars } from '../api/accounts';
import type { BilibiliSort, BilibiliVideo } from '../api/bilibili';
import type { useBilibiliLibrary } from './useBilibiliLibrary';
import { useVideoGrid } from './useVideoGrid';
import SelectBox from '../SelectBox.vue';
import HighlightedText from './HighlightedText.vue';
import BilibiliIcon from './BilibiliIcon.vue';
import BilibiliChannelAvatar from './BilibiliChannelAvatar.vue';
import BilibiliVideoCover from './BilibiliVideoCover.vue';
import BilibiliVideoReader from './BilibiliVideoReader.vue';
import { bilibiliCollectionBadge, formatBilibiliCount } from './bilibiliVideoView';

const props = defineProps<{
  library: ReturnType<typeof useBilibiliLibrary>;
  active: boolean;
  profileRevision: number;
  videoNotice: string;
}>();
const emit = defineEmits<{ tasks: [] }>();
const {
  channels,
  days,
  videos,
  selected,
  selectedPart,
  filters,
  favoritesOnly,
  favoriteCount,
  favoriteCountError,
  favoriteError,
  error,
  loading,
  saving,
  refresh,
  resetFilters,
  toggleFavorite,
  revision,
} = props.library;
const gallery = ref<HTMLElement>();
const search = ref<HTMLInputElement>();
const avatars = ref<Record<string, string>>({});
const avatarError = ref('');
const toast = ref('');
let toastTimer: ReturnType<typeof setTimeout> | undefined;
let avatarRequest = 0;
const visited = ref(props.active);
const preparing = computed(() => !visited.value && !props.active && videos.value.length > 0);
const { range, tiles, remember, restore, reset, onScroll } = useVideoGrid(
  gallery,
  videos,
  () => props.active || preparing.value,
  video => video.bvid,
);
const sorts: { value: BilibiliSort; label: string }[] = [
  { value: 'published', label: '最新发布' },
  { value: 'views', label: '最多观看' },
  { value: 'likes', label: '最多点赞' },
  { value: 'comments', label: '最多评论' },
];
const channelOptions = computed(() => {
  const id = filters.value.channelId;
  return id && !channels.value.some(channel => channel.id === id)
    ? [...channels.value, { id, name: id, count: 0 }]
    : channels.value;
});
const channelSelectOptions = computed(() => [
  { value: '', label: '全部 UP 主' },
  ...channelOptions.value.map(channel => ({ value: channel.id, label: channel.name })),
]);
const daySelectOptions = computed(() => [
  { value: '', label: '全部日期' },
  ...days.value.map(([day]) => ({ value: day, label: day })),
]);
async function loadAvatars() {
  const token = ++avatarRequest;
  avatarError.value = '';
  try {
    const result = await bilibiliAvatars();
    if (token === avatarRequest) avatars.value = result;
  } catch (e) {
    if (token === avatarRequest) avatarError.value = `无法读取 UP 主头像：${e}`;
  }
}
function notify(text: string) {
  clearTimeout(toastTimer);
  toast.value = text;
  toastTimer = setTimeout(() => {
    toast.value = '';
  }, 3200);
}
async function saveFavorite(video: BilibiliVideo) {
  const enabled = await toggleFavorite(video);
  if (enabled != null) notify(enabled ? '已加入我的收藏' : '已取消收藏');
}
function openVideo(bvid: string) {
  remember(bvid);
  selectedPart.value = 1;
  selected.value = bvid;
}
async function back() {
  const id = selected.value;
  restore(id);
  selected.value = '';
  await nextTick();
  (
    gallery.value?.querySelector<HTMLButtonElement>(`[data-video-id="${CSS.escape(id)}"]`) ??
    search.value
  )?.focus({ preventScroll: true });
}
function retry() {
  refresh();
  void loadAvatars();
}
watch(filters, reset, { deep: true });
watch(
  [() => props.active, () => props.profileRevision],
  ([active]) => {
    if (active) {
      visited.value = true;
      void loadAvatars();
    }
  },
  { immediate: true },
);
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
  } else if (
    !selected.value &&
    (event.ctrlKey || event.metaKey) &&
    event.key.toLowerCase() === 'f'
  ) {
    event.preventDefault();
    search.value?.select();
  }
}
onMounted(() => window.addEventListener('keydown', keydown));
onUnmounted(() => {
  avatarRequest++;
  clearTimeout(toastTimer);
  window.removeEventListener('keydown', keydown);
});
</script>

<template>
  <main
    v-show="active || preparing"
    class="bilibili-library"
    :class="{ preparing }"
    :inert="preparing"
    aria-label="B 站素材库"
  >
    <BilibiliVideoReader
      v-if="selected"
      :key="selected"
      :bvid="selected"
      :initial-part="selectedPart"
      :active="active"
      :revision="revision"
      :avatars="avatars"
      :favorites-only="favoritesOnly"
      :saving="saving.has(selected)"
      :favorite-error="favoriteError"
      :notice="videoNotice"
      @favorite="saveFavorite"
      @back="back"
      @changed="refresh"
      @notice="notify"
    />
    <template v-else>
      <slot v-if="favoritesOnly" name="favorites" />
      <header class="vidhead">
        <b v-if="!favoritesOnly"><BilibiliIcon /> B 站</b>
        <label class="find">
          <input
            id="bili-search"
            ref="search"
            v-model="filters.keyword"
            type="search"
            placeholder="搜索标题、UP 主（支持拼音）"
            aria-label="搜索标题、UP 主（支持拼音）"
          />
          <svg
            viewBox="0 0 24 24"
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
          v-model="filters.channelId"
          label="按 UP 主筛选"
          :options="channelSelectOptions"
          align="right"
        />
        <SelectBox
          v-model="filters.day"
          label="发布日期"
          :options="daySelectOptions"
          align="right"
        />
        <button type="button" class="plain" @click="resetFilters()">重置</button>
      </div>
      <div v-if="videoNotice" class="hint" role="status">{{ videoNotice }}</div>
      <div v-if="favoriteError" class="hint" role="alert">{{ favoriteError }}</div>
      <div
        v-if="error || (favoritesOnly && favoriteCountError) || avatarError"
        class="hint"
        role="alert"
      >
        {{ error || (favoritesOnly && favoriteCountError) || avatarError }}
        <button type="button" class="link" @click="retry">重试</button>
      </div>
      <section
        ref="gallery"
        class="scroll gallery"
        aria-label="B 站视频素材"
        :aria-busy="loading"
        @scroll.passive="onScroll"
      >
        <div
          v-if="range.above"
          class="grid-space"
          aria-hidden="true"
          :style="{ height: range.above + 'px' }"
        />
        <div v-for="video in tiles" :key="video.bvid" class="tile">
          <button
            type="button"
            class="open-video"
            :data-video-id="video.bvid"
            @click="openVideo(video.bvid)"
          >
            <span v-if="preparing" class="cover" aria-hidden="true" />
            <BilibiliVideoCover
              v-else
              :bvid="video.bvid"
              :has-cover="video.hasCover"
              :duration-ms="video.durationMs"
            >
              <template v-if="bilibiliCollectionBadge(video)">
                <span v-if="video.collectedParts === 0" class="uncollected-tag">未采集</span>
                <span class="part-badge"
                  ><i :class="video.collectedParts ? 'dot-ok' : 'dot-pink'" />{{
                    bilibiliCollectionBadge(video)?.text
                  }}</span
                >
              </template>
            </BilibiliVideoCover>
            <span class="meta">
              <BilibiliChannelAvatar
                :channel-id="video.channelId"
                :name="video.channelName"
                :src="avatars[video.channelId]"
              />
              <span>
                <b><HighlightedText :text="video.title" :spans="video.titleSpans" /></b>
                <span class="by channel-line"
                  ><span
                    ><HighlightedText :text="video.channelName" :spans="video.channelSpans" /></span
                  ><small
                    >赞 {{ formatBilibiliCount(video.metrics.likes?.count) }} · 评论
                    {{ formatBilibiliCount(video.metrics.comments?.count) }}</small
                  ></span
                >
                <span class="by"
                  >{{ formatBilibiliCount(video.metrics.views?.count) }} 次观看 ·
                  {{ video.publishedDate }} 发布</span
                >
              </span>
            </span>
          </button>
          <button
            type="button"
            class="star"
            :class="{ on: video.favorite }"
            :aria-pressed="video.favorite"
            :title="video.favorite ? '取消收藏' : '收藏'"
            :aria-label="`${video.favorite ? '取消收藏' : '收藏'} ${video.title}`"
            :disabled="saving.has(video.bvid)"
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
          <template v-else-if="favoritesOnly && favoriteCount === 0"
            >尚未收藏 B 站视频，点击视频标题旁的星标即可收藏。</template
          >
          <template v-else
            >没有匹配的 B 站视频<br /><button type="button" class="link" @click="resetFilters()">
              清除筛选
            </button></template
          >
        </div>
      </section>
    </template>
    <div class="toast" role="status">{{ toast }}</div>
  </main>
</template>
