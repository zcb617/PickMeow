<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue';
import { getShortPostMedia, type ShortPostMediaKind } from '../api/library';

const props = defineProps<{
  id: string;
  depth: number;
  position: number;
  kind: ShortPostMediaKind;
  preview: boolean;
}>();
const container = ref<HTMLElement>();
const dialog = ref<HTMLDialogElement>();
const player = ref<HTMLVideoElement>();
const picture = ref('');
const video = ref('');
const imageFailed = ref(false);
const videoError = ref('');
const loadingVideo = ref(false);
let disposed = false;
let observer: IntersectionObserver | undefined;
let dataReader: FileReader | undefined;

async function loadImage() {
  try {
    const variant = props.preview || props.kind === 'video' ? 'preview' : 'image';
    const blob = await getShortPostMedia(props.id, props.depth, props.position, variant);
    if (!disposed) picture.value = URL.createObjectURL(blob);
  } catch {
    if (!disposed) imageFailed.value = true;
  }
}

function videoUrl(blob: Blob) {
  // Like archived long-article video, bypass WebKitGTK's large Blob seek buffer.
  if (!navigator.platform.startsWith('Linux') || blob.size <= 2 * 1024 * 1024) {
    return Promise.resolve(URL.createObjectURL(blob));
  }
  return new Promise<string>((resolve, reject) => {
    const file = new FileReader();
    dataReader = file;
    file.onloadend = () => {
      dataReader = undefined;
      if (typeof file.result === 'string') resolve(file.result);
      else reject(new Error('视频加载中断'));
    };
    file.readAsDataURL(blob);
  });
}

function releaseVideo() {
  if (player.value) {
    player.value.pause();
    player.value.removeAttribute('src');
    player.value.load();
  }
  if (video.value.startsWith('blob:')) URL.revokeObjectURL(video.value);
  video.value = '';
}

async function play() {
  if (loadingVideo.value || video.value) return;
  loadingVideo.value = true;
  videoError.value = '';
  try {
    const blob = await getShortPostMedia(props.id, props.depth, props.position, 'video');
    if (disposed) return;
    const src = await videoUrl(blob);
    if (!disposed) video.value = src;
    else if (src.startsWith('blob:')) URL.revokeObjectURL(src);
  } catch {
    if (!disposed) videoError.value = '视频无法读取，可能已失效或网络不可用。';
  } finally {
    if (!disposed) loadingVideo.value = false;
  }
}

function videoFailed() {
  if (disposed || !video.value) return;
  videoError.value = '无法在工作台内播放此视频。';
  releaseVideo();
}

onMounted(() => {
  if (!container.value || props.kind === 'unsupported') return;
  observer = new IntersectionObserver(entries => {
    if (disposed || !entries.some(entry => entry.isIntersecting)) return;
    observer?.disconnect();
    void loadImage();
  });
  observer.observe(container.value);
});

onBeforeUnmount(() => {
  disposed = true;
  observer?.disconnect();
  dataReader?.abort();
  dialog.value?.close();
  releaseVideo();
  if (picture.value) URL.revokeObjectURL(picture.value);
});
</script>

<template>
  <figure ref="container" class="short-media" :class="{ thumbnail: preview }">
    <template v-if="preview">
      <img v-if="picture && !imageFailed" :src="picture" alt="" @error="imageFailed = true" />
      <span v-if="kind === 'video'" class="play-mark" title="视频" aria-label="视频">▶</span>
      <span v-else-if="!picture || imageFailed" class="placeholder">{{
        kind === 'unsupported' ? '媒体' : imageFailed ? '图片不可用' : '图片'
      }}</span>
    </template>
    <template v-else-if="kind === 'video'">
      <video
        v-if="video"
        ref="player"
        :src="video"
        :poster="!imageFailed && picture ? picture : undefined"
        aria-label="推文视频"
        controls
        playsinline
        autoplay
        @keydown.up.stop
        @keydown.down.stop
        @error="videoFailed"
      ></video>
      <button v-else type="button" class="video-preview" :disabled="loadingVideo" @click="play">
        <img v-if="picture && !imageFailed" :src="picture" alt="" @error="imageFailed = true" />
        <span>{{ loadingVideo ? '正在读取视频…' : '▶ 播放视频' }}</span>
      </button>
      <figcaption v-if="videoError" role="status">{{ videoError }}</figcaption>
    </template>
    <template v-else-if="kind === 'image' && picture && !imageFailed">
      <button class="zoom-preview" type="button" aria-label="放大配图" @click="dialog?.showModal()">
        <img :src="picture" alt="推文配图" @error="imageFailed = true" />
      </button>
      <dialog ref="dialog" class="zoom" aria-label="推文大图" @click.self="dialog?.close()">
        <img :src="picture" alt="推文大图" />
        <button type="button" autofocus @click="dialog?.close()">关闭</button>
      </dialog>
    </template>
    <figcaption v-else class="placeholder">
      {{
        kind === 'unsupported'
          ? '此媒体格式暂不支持'
          : imageFailed
            ? '图片不可用，可能已失效或网络不可用。'
            : '正在读取配图…'
      }}
    </figcaption>
  </figure>
</template>

<style scoped>
.short-media {
  min-width: 0;
  margin: 0;
}
.thumbnail {
  position: relative;
  display: grid;
  place-items: center;
  aspect-ratio: 1;
  overflow: hidden;
  border-radius: 5px;
  background: #e9eef5;
}
.thumbnail > img {
  position: absolute;
  width: 100%;
  height: 100%;
  object-fit: cover;
}
.play-mark,
.video-preview span {
  position: relative;
  padding: 2px 8px;
  border-radius: 12px;
  color: white;
  background: rgb(0 0 0 / 72%);
}
.placeholder,
figcaption {
  color: var(--muted);
  font-size: 11px;
  white-space: normal;
  text-align: center;
}
figcaption {
  padding: 8px;
}
.zoom-preview,
.video-preview {
  display: grid;
  place-items: center;
  width: 100%;
  border: 0;
  padding: 0;
  overflow: hidden;
}
.zoom-preview {
  cursor: zoom-in;
  background: transparent;
}
.video-preview {
  min-height: 100px;
  background: #18202c;
}
.video-preview > * {
  grid-area: 1 / 1;
}
.zoom-preview img,
.video-preview img,
video {
  display: block;
  max-width: 100%;
  max-height: 65vh;
  object-fit: contain;
}
video {
  width: 100%;
  background: #000;
}
.zoom {
  padding: 0;
  border: 0;
  overflow: visible;
  background: transparent;
}
.zoom::backdrop {
  background: rgb(0 0 0 / 78%);
}
.zoom img {
  display: block;
  max-width: 94vw;
  max-height: 88vh;
  object-fit: contain;
}
.zoom button {
  position: absolute;
  top: 8px;
  right: 8px;
}
</style>
