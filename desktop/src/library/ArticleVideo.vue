<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue';
import {
  getArticleVideoPoster,
  openArticleVideo,
  startArticleVideo,
  stopArticleVideo,
  type ArticleVideoPlaybackDto,
} from '../api/library';

const props = defineProps<{
  id: string;
  versionId?: number;
  position: number;
  missing: string | null;
  onlineVideoUrl?: string | null;
  sourceBusy: boolean;
}>();
const emit = defineEmits<{ openOriginal: [] }>();
const local = computed(() => props.missing === null);
const source = ref('');
const container = ref<HTMLElement>();
const player = ref<HTMLVideoElement>();
const poster = ref('');
const playback = ref<ArticleVideoPlaybackDto>();
const loading = ref(false);
const opening = ref(false);
const readError = ref('');
const decodeError = ref(false);
const externalError = ref('');
const playHint = ref('');
const speed = ref(1);
let disposed = false;
let observer: IntersectionObserver | undefined;
let attempt = 0;
let revoking: Promise<void> | undefined;

function revoke({ playbackId }: ArticleVideoPlaybackDto) {
  return stopArticleVideo(playbackId).catch(() => {
    // The playback server also invalidates grants on window close or expiry.
  });
}

async function loadPoster() {
  try {
    const bytes = await getArticleVideoPoster(props.id, props.versionId ?? null, props.position);
    if (!disposed && bytes.byteLength) {
      poster.value = URL.createObjectURL(new Blob([bytes], { type: 'image/jpeg' }));
    }
  } catch {
    // A missing or undecodable poster must not prevent opening the video.
  }
}

function releasePlayback() {
  attempt++;
  loading.value = false;
  const grant = playback.value;
  playback.value = undefined;
  source.value = '';
  const element = player.value;
  if (element) {
    element.pause();
    element.removeAttribute('src');
    element.load();
  }
  if (grant) revoking = revoke(grant);
}

function releaseHiddenPlayback() {
  // Revocation can surface as a media error before the hide notification arrives.
  decodeError.value = false;
  readError.value = '';
  releasePlayback();
}

function playbackFailed() {
  if (disposed || !source.value) return;
  decodeError.value = true;
  playHint.value = '';
  releasePlayback();
}

async function playVideo() {
  const onlineUrl = props.onlineVideoUrl;
  if (loading.value || source.value || (!local.value && !onlineUrl)) return;
  const request = ++attempt;
  loading.value = true;
  readError.value = '';
  decodeError.value = false;
  externalError.value = '';
  playHint.value = '';
  speed.value = 1;
  try {
    if (onlineUrl) {
      source.value = onlineUrl;
    } else {
      await revoking;
      if (request !== attempt) return;
      const grant = await startArticleVideo(props.id, props.versionId ?? null, props.position);
      if (request !== attempt) {
        void revoke(grant);
        return;
      }
      playback.value = grant;
      source.value = grant.url;
    }
    await nextTick();
    if (request !== attempt) return;
    const element = player.value;
    if (!element) {
      playbackFailed();
      return;
    }
    element.focus({ preventScroll: true });
    try {
      await element.play();
    } catch (e) {
      if (request !== attempt) return;
      // Pausing while the first frame buffers cancels play(), not the video.
      if (e instanceof DOMException && e.name === 'AbortError') return;
      if (e instanceof DOMException && e.name === 'NotAllowedError') {
        playHint.value = '视频已加载，请点击播放器的播放键。';
      } else {
        playbackFailed();
      }
    }
  } catch (e) {
    if (request === attempt) {
      if (onlineUrl) {
        playbackFailed();
      } else {
        readError.value = `无法读取本地视频：${e}`;
        releasePlayback();
      }
    }
  } finally {
    if (request === attempt) loading.value = false;
  }
}

async function openExternal() {
  if (opening.value) return;
  opening.value = true;
  externalError.value = '';
  try {
    await openArticleVideo(props.id, props.versionId ?? null, props.position);
  } catch (e) {
    if (!disposed) externalError.value = `无法用外部播放器打开：${e}`;
  } finally {
    if (!disposed) opening.value = false;
  }
}

function setSpeed() {
  if (player.value) player.value.playbackRate = speed.value;
}

onMounted(() => {
  window.addEventListener('pagehide', releasePlayback);
  window.addEventListener('window-hidden-to-tray', releaseHiddenPlayback);
  if (!local.value || !container.value) return;
  observer = new IntersectionObserver(entries => {
    if (disposed || !entries.some(entry => entry.isIntersecting)) return;
    observer?.disconnect();
    void loadPoster();
  });
  observer.observe(container.value);
});

onBeforeUnmount(() => {
  disposed = true;
  observer?.disconnect();
  window.removeEventListener('pagehide', releasePlayback);
  window.removeEventListener('window-hidden-to-tray', releaseHiddenPlayback);
  releasePlayback();
  if (poster.value) URL.revokeObjectURL(poster.value);
});
</script>

<template>
  <figure ref="container" class="article-video" @keydown.up.stop @keydown.down.stop>
    <span v-if="local || onlineVideoUrl" class="video-source">{{
      local ? '本地视频' : '在线视频'
    }}</span>
    <p v-if="missing" class="video-note">
      {{ missing === '未保存' ? '视频未保存到本地。' : `${missing}，未保存到本地。` }}
    </p>
    <template v-if="source">
      <video
        ref="player"
        :src="source"
        preload="metadata"
        :poster="poster || undefined"
        :aria-label="local ? '归档视频' : '在线视频'"
        controls
        playsinline
        tabindex="0"
        @error="playbackFailed"
        @ended="releasePlayback"
        @play="playHint = ''"
        @ratechange="speed = player?.playbackRate ?? 1"
      ></video>
      <div class="playback-actions">
        <label>
          播放倍速
          <select v-model.number="speed" aria-label="播放倍速" @change="setSpeed">
            <option v-for="rate in [0.5, 0.75, 1, 1.25, 1.5, 2]" :key="rate" :value="rate">
              {{ rate }}×
            </option>
          </select>
        </label>
        <button type="button" @click="releasePlayback">关闭播放器</button>
      </div>
      <p v-if="playHint" role="status">{{ playHint }}</p>
    </template>
    <button
      v-else-if="local || onlineVideoUrl"
      class="preview"
      type="button"
      :disabled="loading"
      :aria-label="local ? '播放视频' : '播放在线视频'"
      @click="playVideo"
    >
      <img v-if="poster" :src="poster" alt="视频首帧" />
      <span>{{ loading ? '正在读取视频…' : local ? '播放视频' : '播放在线视频' }}</span>
    </button>
    <p v-if="readError" class="notice" role="alert">{{ readError }}</p>
    <template v-if="decodeError && local">
      <p class="notice" role="alert">无法在工作台内播放此视频。</p>
      <button type="button" :disabled="opening" @click="openExternal">用外部播放器打开</button>
      <p v-if="externalError" class="notice" role="alert">{{ externalError }}</p>
    </template>
    <template v-if="!local && (!onlineVideoUrl || decodeError)">
      <p v-if="decodeError" class="notice" role="alert">无法播放在线视频，可重试或打开原帖。</p>
      <button type="button" :disabled="sourceBusy" @click="emit('openOriginal')">打开原帖</button>
    </template>
  </figure>
</template>

<style scoped>
.article-video {
  margin: 12px 0;
}
.video-source,
.video-note {
  color: var(--muted);
  font-size: 12px;
}
.video-source {
  display: inline-block;
  margin-bottom: 4px;
  padding: 2px 6px;
  border: 1px solid var(--line);
  border-radius: 4px;
}
.preview {
  display: grid;
  place-items: center;
  width: 100%;
  min-height: 120px;
  padding: 0;
  overflow: hidden;
  border: 0;
  background: #18202c;
}
.preview > * {
  grid-area: 1 / 1;
}
.preview span {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 9px 16px;
  border-radius: 24px;
  background: rgb(0 0 0 / 70%);
  color: white;
  font-size: 14px;
}
.preview:hover span {
  background: var(--accent);
}
.preview span::before {
  content: '';
  border: 7px solid transparent;
  border-right: none;
  border-left: 11px solid currentColor;
}
img,
video {
  display: block;
  width: 100%;
  max-height: 65vh;
  object-fit: contain;
  background: #000;
}
.playback-actions,
.playback-actions label {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
}
.playback-actions {
  margin-top: 6px;
}
p {
  margin: 6px 0;
}
</style>
