<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watchEffect } from 'vue';
import {
  getYoutubeVideo,
  openYoutubeChannel,
  openYoutubeSource,
  syncYoutubeMetrics,
  youtubeMetricHistory,
  type YoutubeMetricHistory,
  type YoutubeVideo,
  type YoutubeVideoDetail,
} from '../api/youtube';
import HighlightedText from './HighlightedText.vue';
import YoutubeChannelAvatar from './YoutubeChannelAvatar.vue';
import YoutubeVideoCover from './YoutubeVideoCover.vue';
import { useYoutubePlayback } from './useYoutubePlayback';
import {
  formatYoutubeCount,
  formatYoutubeDuration,
  formatYoutubeObservation,
  youtubeMetricLabels,
  youtubeSearchSpans,
  youtubeSegmentTiming,
  youtubeTranscriptLines,
} from './youtubeVideoView';

const props = defineProps<{
  id: string;
  keyword: string;
  avatars: Record<string, string>;
  notice: string;
  favoritesOnly: boolean;
  saving: boolean;
  favoriteError: string;
}>();
const emit = defineEmits<{
  back: [];
  metricsChanged: [synced: boolean];
  favorite: [video: YoutubeVideo];
}>();
const backButton = ref<HTMLButtonElement>();
const article = ref<HTMLElement>();
const detail = ref<YoutubeVideoDetail>();
const history = ref<YoutubeMetricHistory>();
const detailError = ref('');
const historyError = ref('');
const syncError = ref('');
const sourceError = ref('');
const loadingHistory = ref(false);
const syncing = ref(false);
const opening = ref(false);
const expanded = ref(false);
const player = ref<HTMLElement>();
const playback = useYoutubePlayback();
const summary = computed(() => detail.value?.summary);
const playing = computed(() => playback.session.value?.id === props.id);

watchEffect(
  onCleanup => {
    if (!player.value || !article.value) return;
    const anchor = { id: props.id, area: player.value, viewport: article.value };
    playback.anchor.value = anchor;
    onCleanup(() => {
      if (playback.anchor.value === anchor) playback.anchor.value = undefined;
    });
  },
  { flush: 'post' },
);

function play(startMs = 0) {
  if (!summary.value) return;
  playback.play(summary.value, startMs);
  player.value?.scrollIntoView({ block: 'nearest' });
}
const transcript = computed(() => detail.value?.transcript);
const lines = computed(() =>
  transcript.value ? youtubeTranscriptLines(transcript.value.text, transcript.value.segments) : [],
);
const latest = computed(() => history.value?.latest ?? summary.value?.metrics);
const lastObservation = computed(() => history.value?.snapshots[0]?.observedMs);

async function loadDetail() {
  detailError.value = '';
  try {
    detail.value = await getYoutubeVideo(props.id);
    if (playing.value || props.keyword) {
      await nextTick();
      if (playing.value) player.value?.scrollIntoView({ block: 'nearest' });
      else article.value?.querySelector('mark')?.scrollIntoView({ block: 'center' });
    }
  } catch (e) {
    detailError.value = `无法打开视频素材：${e}`;
  }
}
async function loadHistory() {
  loadingHistory.value = true;
  historyError.value = '';
  try {
    history.value = await youtubeMetricHistory(props.id);
  } catch (e) {
    historyError.value = `互动历史读取失败：${e}`;
  } finally {
    loadingHistory.value = false;
  }
}
async function syncMetrics() {
  if (syncing.value || loadingHistory.value) return;
  syncing.value = true;
  syncError.value = '';
  let synced = false;
  try {
    const nextHistory = await syncYoutubeMetrics(props.id);
    const top = article.value?.scrollTop;
    history.value = nextHistory;
    historyError.value = '';
    expanded.value = true;
    await nextTick();
    if (article.value && top != null) article.value.scrollTop = top;
    synced = true;
  } catch (e) {
    syncError.value = `同步互动未完成：${e}`;
  } finally {
    syncing.value = false;
    emit('metricsChanged', synced);
  }
}
async function openSource(target: 'channel' | 'video') {
  if (opening.value) return;
  opening.value = true;
  sourceError.value = '';
  try {
    if (target === 'channel') await openYoutubeChannel(props.id);
    else await openYoutubeSource(props.id);
  } catch (e) {
    sourceError.value = `无法打开${target === 'channel' ? '频道主页' : '原视频'}：${e}`;
  } finally {
    opening.value = false;
  }
}
onMounted(() => {
  backButton.value?.focus({ preventScroll: true });
  void loadDetail();
  void loadHistory();
});
</script>

<template>
  <header class="vidhead">
    <button ref="backButton" class="plain" type="button" @click="emit('back')">
      {{ favoritesOnly ? '← 返回收藏' : '← 返回视频' }}
    </button>
    <span class="muted">{{ `/ ${favoritesOnly ? '我的收藏' : 'YouTube'} / 逐字稿` }}</span>
  </header>
  <article ref="article" class="scroll" aria-label="视频逐字稿阅读">
    <div class="reading youtube-reading">
      <div v-if="notice" class="hint" role="status">{{ notice }}</div>
      <template v-if="summary && transcript">
        <h2>
          <HighlightedText
            :text="summary.title"
            :spans="youtubeSearchSpans(summary.title, keyword)"
          />
        </h2>
        <div class="by">
          <button
            type="button"
            class="channel-home"
            title="在系统浏览器中打开 YouTube 频道主页"
            :disabled="opening"
            @click="openSource('channel')"
          >
            <YoutubeChannelAvatar :video="summary" :src="avatars[summary.channelId]" />
            <HighlightedText
              :text="summary.channelName"
              :spans="youtubeSearchSpans(summary.channelName, keyword)"
            />
          </button>
          <span>· {{ summary.publishedDate }} 发布</span>

          <button
            type="button"
            :aria-pressed="summary.favorite"
            :disabled="saving"
            @click="emit('favorite', summary)"
          >
            {{ summary.favorite ? '取消收藏' : '收藏' }}
          </button>
          <button type="button" :disabled="syncing || loadingHistory" @click="syncMetrics">
            {{ syncing ? '同步中…' : '同步互动' }}
          </button>
        </div>
        <div v-if="favoriteError" class="hint" role="alert">{{ favoriteError }}</div>
        <div v-if="syncError" class="hint" role="alert">{{ syncError }}</div>
        <details
          id="metrics"
          :open="expanded"
          @toggle="expanded = ($event.currentTarget as HTMLDetailsElement).open"
        >
          <summary class="metrics" title="展开互动历史">
            <span v-for="(label, name) in youtubeMetricLabels" :key="name"
              >{{ label }}
              <span
                :title="
                  latest?.[name]
                    ? `观测时间：${formatYoutubeObservation(latest[name].observedMs)}`
                    : undefined
                "
                >{{ formatYoutubeCount(latest?.[name]?.count) }}</span
              ></span
            >
            <span v-if="lastObservation != null"
              >数据更新于：{{ formatYoutubeObservation(lastObservation) }}</span
            >
            <span v-else-if="loadingHistory">正在读取互动历史…</span>
            <span v-else-if="history">暂无互动数据</span>
          </summary>
          <div v-if="historyError" class="hint" role="alert">
            {{ historyError }}
            <button class="link" type="button" @click="loadHistory">重试读取</button>
          </div>
          <template v-else-if="history">
            <table v-if="history.snapshots.length" aria-label="YouTube 互动历史">
              <thead>
                <tr>
                  <th scope="col">更新时间</th>
                  <th v-for="(label, name) in youtubeMetricLabels" :key="name" scope="col">
                    {{ label }}
                  </th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="(snapshot, i) in history.snapshots" :key="i">
                  <td>{{ formatYoutubeObservation(snapshot.observedMs) }}</td>
                  <td v-for="(_, name) in youtubeMetricLabels" :key="name">
                    {{ formatYoutubeCount(snapshot.values[name]) }}
                  </td>
                </tr>
              </tbody>
            </table>
            <p v-else>暂无成功观测记录。</p>
          </template>
        </details>
        <button
          class="source"
          type="button"
          :disabled="opening"
          title="在系统浏览器中打开原视频"
          @click="openSource('video')"
        >
          {{ summary.url }} ↗
        </button>
        <div v-if="sourceError" class="hint" role="alert">{{ sourceError }}</div>
        <div class="player">
          <div ref="player" class="player-area">
            <button
              v-if="!playing"
              type="button"
              class="poster"
              aria-label="播放视频"
              @click="play()"
            >
              <YoutubeVideoCover
                :id="id"
                :has-cover="summary.hasCover"
                :duration-ms="summary.durationMs"
              />
            </button>
          </div>
        </div>
        <div class="body transcript" role="region" aria-label="逐字稿原文">
          <h3 style="margin-bottom: 12px">逐字稿</h3>
          <p v-for="(line, i) in lines" :key="i">
            <span class="stamp">
              <template v-for="(segment, j) in line.segments" :key="j">
                <button
                  v-if="segment.startMs != null"
                  type="button"
                  :title="youtubeSegmentTiming(segment)"
                  @click="play(segment.startMs)"
                >
                  <time :datetime="`PT${segment.startMs / 1000}S`">{{
                    formatYoutubeDuration(segment.startMs, true)
                  }}</time>
                </button>
              </template>
            </span>
            <span style="white-space: pre-wrap"
              ><HighlightedText :text="line.text" :spans="youtubeSearchSpans(line.text, keyword)"
            /></span>
          </p>
        </div>
      </template>
      <div v-else-if="detailError" class="hint" role="alert">
        {{ detailError }} <button class="link" type="button" @click="loadDetail">重试读取</button>
      </div>
      <div v-else role="status">正在读取逐字稿…</div>
    </div>
  </article>
</template>
