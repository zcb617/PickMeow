<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, shallowRef, watch, watchEffect } from 'vue';
import {
  youtubePlayerOrigin,
  type YoutubePlaybackAnchor,
  type YoutubePlaybackSession,
} from './useYoutubePlayback';

const props = defineProps<{
  session: YoutubePlaybackSession;
  anchor: YoutubePlaybackAnchor | undefined;
  floating: boolean;
}>();
const emit = defineEmits<{ stop: []; restore: [] }>();

// iframe 必须始终留在工作台根节点；移动到另一个 DOM 父节点也会令它重新加载。
const frame = ref<HTMLIFrameElement>();
const inlineStyle = shallowRef<Record<string, string>>();
function measureInline() {
  const anchor = props.anchor;
  if (!anchor || anchor.id !== props.session.id) {
    inlineStyle.value = undefined;
    return;
  }
  const area = anchor.area.getBoundingClientRect();
  const clip = anchor.viewport.getBoundingClientRect();
  if (!area.width || !area.height) {
    inlineStyle.value = undefined;
    return;
  }
  // 内嵌播放仍跟随逐字稿滚动，并在阅读区边缘裁切，不盖住页头和滚动条。
  const insets = [
    clip.top - area.top,
    area.right - (clip.left + anchor.viewport.clientWidth),
    area.bottom - (clip.top + anchor.viewport.clientHeight),
    clip.left - area.left,
  ].map(delta => `${Math.max(0, delta)}px`);
  inlineStyle.value = {
    left: `${area.left}px`,
    top: `${area.top}px`,
    width: `${area.width}px`,
    height: `${area.height}px`,
    clipPath: `inset(${insets.join(' ')})`,
  };
}
watchEffect(
  onCleanup => {
    measureInline();
    const anchor = props.anchor;
    if (!anchor) return;
    const observer = new ResizeObserver(measureInline);
    observer.observe(anchor.area);
    observer.observe(anchor.viewport);
    if (anchor.area.parentElement?.parentElement) {
      observer.observe(anchor.area.parentElement.parentElement);
    }
    anchor.viewport.addEventListener('scroll', measureInline, { passive: true });
    onCleanup(() => {
      observer.disconnect();
      anchor.viewport.removeEventListener('scroll', measureInline);
    });
  },
  { flush: 'post' },
);

const gap = 16;
const defaultWidth = 360;
const ratio = 9 / 16;
// YouTube 要求嵌入视口至少为 200×200，避免缩小后失去播放控制。
const minWidth = Math.ceil(200 / ratio);
const viewport = shallowRef({ width: innerWidth, height: innerHeight });
type Box = { x: number; y: number; width: number };
const position = shallowRef<Box>();
const clamp = (value: number, min: number, max: number) => Math.min(max, Math.max(min, value));
const box = computed<Box>(() => {
  const bounds = viewport.value;
  const width = Math.min(
    position.value?.width ?? defaultWidth,
    bounds.width - 2 * gap,
    (bounds.height - 2 * gap) / ratio,
  );
  const right = bounds.width - gap - width;
  const bottom = bounds.height - gap - width * ratio;
  return {
    width,
    x: clamp(position.value?.x ?? right, gap, right),
    y: clamp(position.value?.y ?? bottom, gap, bottom),
  };
});
const floatingStyle = computed(() => ({
  left: `${box.value.x}px`,
  top: `${box.value.y}px`,
  width: `${box.value.width}px`,
  height: `${box.value.width * ratio}px`,
}));

const corners = [
  { name: 'nw', x: -1, y: -1 },
  { name: 'ne', x: 1, y: -1 },
  { name: 'sw', x: -1, y: 1 },
  { name: 'se', x: 1, y: 1 },
] as const;
const gesture = shallowRef<{
  pointer: number;
  start: Box;
  mouseX: number;
  mouseY: number;
  corner?: (typeof corners)[number];
}>();
function beginGesture(event: PointerEvent, corner?: (typeof corners)[number]) {
  if (!event.isPrimary || event.button !== 0 || gesture.value) return;
  event.preventDefault();
  (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
  gesture.value = {
    pointer: event.pointerId,
    start: box.value,
    mouseX: event.clientX,
    mouseY: event.clientY,
    corner,
  };
}
function moveGesture(event: PointerEvent) {
  const drag = gesture.value;
  if (!drag || drag.pointer !== event.pointerId) return;
  const { start, corner } = drag;
  const dx = event.clientX - drag.mouseX;
  const dy = event.clientY - drag.mouseY;
  if (!corner) {
    const { width, height } = viewport.value;
    position.value = {
      x: clamp(start.x + dx, gap, width - gap - start.width),
      y: clamp(start.y + dy, gap, height - gap - start.width * ratio),
      width: start.width,
    };
    return;
  }
  const oppositeX = corner.x === 1 ? start.x : start.x + start.width;
  const oppositeY = corner.y === 1 ? start.y : start.y + start.width * ratio;
  const max = Math.min(
    corner.x === 1 ? viewport.value.width - gap - oppositeX : oppositeX - gap,
    (corner.y === 1 ? viewport.value.height - gap - oppositeY : oppositeY - gap) / ratio,
  );
  const delta = (dx * corner.x + dy * corner.y * ratio) / (1 + ratio * ratio);
  const width = clamp(start.width + delta, Math.min(minWidth, max), max);
  position.value = {
    width,
    x: corner.x === 1 ? oppositeX : oppositeX - width,
    y: corner.y === 1 ? oppositeY : oppositeY - width * ratio,
  };
}
function endGesture(event: PointerEvent) {
  if (event.pointerId === gesture.value?.pointer) gesture.value = undefined;
}
function resize() {
  gesture.value = undefined;
  viewport.value = { width: innerWidth, height: innerHeight };
  measureInline();
}
watch(
  () => props.floating,
  () => {
    gesture.value = undefined;
  },
);

// YouTube 内嵌播放器的消息桥仅用于同一视频上的时间戳跳转。普通切页不向播放器发命令。
const playerId = 'workspace-youtube';
let ready = false;
let pendingSeek: number | undefined;
let listenTimer: number | undefined;
function send(event: object) {
  frame.value?.contentWindow?.postMessage(
    JSON.stringify({ id: playerId, channel: 'widget', ...event }),
    youtubePlayerOrigin,
  );
}
function listen() {
  send({ event: 'listening' });
}
function awaitPlayer() {
  window.clearInterval(listenTimer);
  const deadline = performance.now() + 10_000;
  // iframe 已加载并不代表内部播放器已准备好，允许在缓冲期间点击时间戳。
  listen();
  listenTimer = window.setInterval(() => {
    if (performance.now() >= deadline) window.clearInterval(listenTimer);
    else listen();
  }, 250);
}
function applySeek() {
  if (!ready || pendingSeek === undefined) return;
  send({ event: 'command', func: 'seekTo', args: [pendingSeek, true] });
  send({ event: 'command', func: 'playVideo', args: [] });
  pendingSeek = undefined;
}
function receive(event: MessageEvent) {
  if (
    event.origin !== youtubePlayerOrigin ||
    event.source !== frame.value?.contentWindow ||
    typeof event.data !== 'string'
  )
    return;
  try {
    const message = JSON.parse(event.data);
    if (message?.id !== playerId) return;
    if (message.event === 'readyToListen') {
      listen();
      return;
    }
    if (!['initialDelivery', 'onReady'].includes(message.event)) return;
    ready = true;
    window.clearInterval(listenTimer);
    applySeek();
  } catch {
    // 忽略 YouTube 播放器的非 JSON 消息。
  }
}
watch(
  () => props.session.seek,
  seek => {
    if (!seek) return;
    pendingSeek = seek.seconds;
    if (ready) applySeek();
    else awaitPlayer();
  },
);
onMounted(() => {
  window.addEventListener('resize', resize);
  window.addEventListener('message', receive);
});
onUnmounted(() => {
  window.clearInterval(listenTimer);
  window.removeEventListener('resize', resize);
  window.removeEventListener('message', receive);
});
</script>

<template>
  <div
    class="youtube-playback"
    :class="{ floating, 'not-positioned': !floating && !inlineStyle, dragging: gesture }"
    :style="floating ? floatingStyle : inlineStyle"
    @pointermove="moveGesture"
    @pointerup="endGesture"
    @pointercancel="endGesture"
    @lostpointercapture="endGesture"
  >
    <iframe
      ref="frame"
      :src="session.src"
      :title="session.title"
      allow="autoplay; encrypted-media; fullscreen"
      allowfullscreen
      referrerpolicy="strict-origin-when-cross-origin"
      @load="listen"
    />
    <template v-if="floating">
      <div class="move-handle" title="拖动视频小窗" @pointerdown="beginGesture($event)"><i /></div>
      <div class="actions">
        <button
          type="button"
          title="还原到原视频详情"
          aria-label="还原到原视频详情"
          @click="emit('restore')"
        >
          <svg viewBox="0 0 16 16" aria-hidden="true">
            <path d="M3 8V3h5m5 5v5H8M3 3l4 4m6 6L9 9" />
          </svg>
        </button>
        <button type="button" title="关闭视频小窗" aria-label="关闭视频小窗" @click="emit('stop')">
          <svg viewBox="0 0 16 16" aria-hidden="true"><path d="m4 4 8 8m0-8-8 8" /></svg>
        </button>
      </div>
      <div
        v-for="corner in corners"
        :key="corner.name"
        class="resize-handle"
        :class="corner.name"
        aria-hidden="true"
        @pointerdown="beginGesture($event, corner)"
      />
    </template>
  </div>
</template>

<style scoped>
.youtube-playback {
  position: fixed;
  z-index: 1;
  overflow: hidden;
  border-radius: 12px;
  background: #111;
}
.not-positioned {
  visibility: hidden;
}
.floating {
  z-index: 6;
  box-shadow: 0 4px 16px rgb(19 34 54 / 22%);
}
iframe {
  display: block;
  width: 100%;
  height: 100%;
  border: 0;
}
.actions,
.move-handle {
  position: absolute;
  opacity: 0;
  transition: opacity 140ms ease;
}
.floating:hover :is(.actions, .move-handle),
.floating:focus-within :is(.actions, .move-handle),
.dragging .move-handle {
  opacity: 1;
}
.actions {
  top: 8px;
  right: 9px;
  display: flex;
  gap: 4px;
}
.actions button {
  display: grid;
  place-items: center;
  width: 26px;
  height: 26px;
  min-height: 0;
  padding: 0;
  color: white;
  background: #191919cf;
  border: 0;
  border-radius: 5px;
  cursor: pointer;
}
.actions button:hover,
.actions button:focus-visible {
  background: #3b3b3b;
}
.actions svg {
  width: 16px;
  height: 16px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.5;
  stroke-linecap: round;
  stroke-linejoin: round;
}
.move-handle {
  top: 4px;
  left: 50%;
  transform: translateX(-50%);
  display: grid;
  place-items: center;
  width: 44px;
  height: 20px;
  border-radius: 6px;
  background: #191919cf;
  cursor: grab;
  touch-action: none;
}
.move-handle i {
  width: 22px;
  height: 3px;
  border-radius: 3px;
  background: #fffd;
}
.dragging .move-handle {
  cursor: grabbing;
}
.resize-handle {
  position: absolute;
  width: 13px;
  height: 13px;
  touch-action: none;
}
.nw,
.ne {
  top: 0;
}
.sw,
.se {
  bottom: 0;
}
.nw,
.sw {
  left: 0;
}
.ne,
.se {
  right: 0;
}
.nw,
.se {
  cursor: nwse-resize;
}
.ne,
.sw {
  cursor: nesw-resize;
}
</style>
