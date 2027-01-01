<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue';
import {
  bilibiliMetricHistory,
  getBilibiliVideo,
  openBilibiliChannel,
  openBilibiliSource,
  syncBilibiliMetrics,
  type BilibiliMetricHistory as MetricHistory,
  type BilibiliVideo,
  type BilibiliVideoDetail,
} from '../api/bilibili';
import { collectContent } from '../api/collection';
import BilibiliChannelAvatar from './BilibiliChannelAvatar.vue';
import BilibiliVideoCover from './BilibiliVideoCover.vue';
import BilibiliMetricHistory from './BilibiliMetricHistory.vue';
import BilibiliTranscript from './BilibiliTranscript.vue';
import { formatVideoDuration } from './videoView';

const props = defineProps<{
  bvid: string;
  initialPart: number;
  active: boolean;
  revision: number;
  avatars: Record<string, string>;
  favoritesOnly: boolean;
  saving: boolean;
  favoriteError: string;
  notice: string;
}>();
const emit = defineEmits<{
  back: [];
  favorite: [video: BilibiliVideo];
  changed: [];
  notice: [text: string];
}>();
const backButton = ref<HTMLButtonElement>();
const article = ref<HTMLElement>();
const detail = ref<BilibiliVideoDetail>();
const history = ref<MetricHistory>();
const detailError = ref('');
const historyError = ref('');
const actionError = ref('');
const loadingHistory = ref(false);
const syncing = ref(false);
const opening = ref(false);
const collecting = ref<number>();
const activePart = ref(props.initialPart);
const summary = computed(() => detail.value?.summary);
const multi = computed(() => (summary.value?.partCount ?? 1) > 1);
const part = computed(
  () => detail.value?.parts.find(p => p.part === activePart.value) ?? detail.value?.parts[0],
);
const partUrl = computed(() => (multi.value ? part.value?.sourceUrl : summary.value?.url));
let version = 0;
let disposed = false;
async function loadDetail() {
  const token = ++version;
  detailError.value = '';
  try {
    const result = await getBilibiliVideo(props.bvid);
    if (token === version) detail.value = result;
  } catch (e) {
    if (token === version) detailError.value = `无法打开视频素材：${e}`;
  }
}
async function loadHistory() {
  loadingHistory.value = true;
  historyError.value = '';
  try {
    const result = await bilibiliMetricHistory(props.bvid);
    if (!disposed) history.value = result;
  } catch (e) {
    if (!disposed) historyError.value = `互动历史读取失败：${e}`;
  } finally {
    if (!disposed) loadingHistory.value = false;
  }
}
async function syncMetrics() {
  if (syncing.value || loadingHistory.value) return;
  syncing.value = true;
  actionError.value = '';
  try {
    const result = await syncBilibiliMetrics(props.bvid);
    if (disposed) return;
    history.value = result;
    emit('changed');
    emit('notice', '已同步互动数据，逐字稿未改变');
  } catch (e) {
    if (!disposed) actionError.value = `同步互动未完成：${e}`;
  } finally {
    if (!disposed) syncing.value = false;
  }
}
async function openSource(channel = false) {
  if (opening.value || !summary.value) return;
  opening.value = true;
  actionError.value = '';
  try {
    if (channel) await openBilibiliChannel(summary.value.channelId);
    else await openBilibiliSource(props.bvid, multi.value ? part.value?.part : undefined);
  } catch (e) {
    if (!disposed) actionError.value = `无法打开${channel ? 'UP 主空间' : '原视频'}：${e}`;
  } finally {
    if (!disposed) opening.value = false;
  }
}
async function collectPart(number: number) {
  if (collecting.value !== undefined) return;
  collecting.value = number;
  activePart.value = number;
  actionError.value = '';
  try {
    const result = await collectContent(
      { mode: 'bilibiliPart', bvid: props.bvid, part: number },
      () => {},
    );
    if (disposed) return;
    if (result.mode !== 'bilibili') throw new Error('采集结果平台不匹配');
    await loadDetail();
    emit('changed');
    if (result.status === 'success') emit('notice', `P${number} 逐字稿采集完成`);
    else actionError.value = '该分集采集未完成，请在「采集任务 → B 站」查看详情。';
  } catch (e) {
    if (!disposed) actionError.value = `单集采集未完成：${e}`;
  } finally {
    if (!disposed) collecting.value = undefined;
  }
}
watch(
  () => props.initialPart,
  number => {
    activePart.value = number;
  },
);
watch(
  () => props.revision,
  () => {
    void loadDetail();
  },
);
watch(
  () => props.active,
  active => {
    if (active) void loadDetail();
  },
);
onMounted(() => {
  backButton.value?.focus({ preventScroll: true });
  void loadDetail();
  void loadHistory();
});
onUnmounted(() => {
  disposed = true;
  version++;
});
async function selectPart(number: number) {
  activePart.value = number;
  await nextTick();
  article.value?.querySelector('.part-item.active')?.scrollIntoView({ block: 'nearest' });
}
</script>

<template>
  <header class="vidhead">
    <button ref="backButton" type="button" class="plain" @click="emit('back')">
      {{ favoritesOnly ? '← 返回收藏' : '← 返回视频' }}
    </button>
    <span class="muted"
      >/ {{ favoritesOnly ? '我的收藏' : 'B 站' }} / {{ multi ? '视频选集' : '逐字稿' }}</span
    >
  </header>
  <article ref="article" class="scroll" aria-label="B 站视频阅读">
    <div v-if="notice" class="hint" role="status">{{ notice }}</div>
    <div v-if="favoriteError || actionError" class="hint" role="alert">
      {{ favoriteError || actionError }}
    </div>
    <template v-if="summary && part">
      <div v-if="!multi" class="reading">
        <h2>{{ summary.title }}</h2>
        <div class="by-bar">
          <button
            type="button"
            class="channel-home"
            title="在系统浏览器中打开 UP 主空间"
            :disabled="opening"
            @click="openSource(true)"
          >
            <BilibiliChannelAvatar
              :channel-id="summary.channelId"
              :name="summary.channelName"
              :src="avatars[summary.channelId]"
            /><span>{{ summary.channelName }}</span>
          </button>
          <span>· {{ summary.publishedDate }} 发布</span>
          <button
            type="button"
            class="push"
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
        <BilibiliMetricHistory
          :summary="summary"
          :history="history"
          :loading="loadingHistory"
          :error="historyError"
          @retry="loadHistory"
        />
        <button type="button" class="source-link" :disabled="opening" @click="openSource()">
          {{ partUrl }} ↗
        </button>
        <div class="cover-stage">
          <button
            type="button"
            class="cover-launch"
            title="在系统浏览器中打开 B 站原视频"
            :disabled="opening"
            @click="openSource()"
          >
            <BilibiliVideoCover
              :bvid="bvid"
              :has-cover="summary.hasCover"
              :duration-ms="summary.durationMs"
            />
            <span class="jump-pill">在 B 站观看 ↗</span>
          </button>
        </div>
        <BilibiliTranscript
          :part="part"
          :multi="false"
          :collecting="collecting === part.part"
          :busy="collecting !== undefined"
          @collect="collectPart(part.part)"
          @source="openSource()"
        />
      </div>
      <div v-else class="bili-multi-wrap">
        <div class="bili-main">
          <h2>{{ summary.title }}</h2>
          <div class="by" style="margin-bottom: 4px">
            {{ summary.publishedDate }} 发布 · 共 {{ summary.partCount }} 集（已采
            {{ summary.collectedParts }} 集）
          </div>
          <BilibiliMetricHistory
            :summary="summary"
            :history="history"
            :loading="loadingHistory"
            :error="historyError"
            @retry="loadHistory"
          />
          <button type="button" class="source-link" :disabled="opening" @click="openSource()">
            {{ partUrl }} ↗
          </button>
          <div class="cover-stage">
            <button
              type="button"
              class="cover-launch"
              title="在系统浏览器中打开 B 站对应分集"
              :disabled="opening"
              @click="openSource()"
            >
              <BilibiliVideoCover
                :bvid="bvid"
                :has-cover="summary.hasCover"
                :duration-ms="part.durationMs"
                ><span class="part-badge"
                  ><i :class="part.collected ? 'dot-ok' : 'dot-pink'" />P{{ part.part }} /
                  {{ summary.partCount }}</span
                ></BilibiliVideoCover
              >
              <span class="jump-pill">在 B 站观看 P{{ part.part }} ↗</span>
            </button>
          </div>
          <BilibiliTranscript
            :part="part"
            multi
            :collecting="collecting === part.part"
            :busy="collecting !== undefined"
            @collect="collectPart(part.part)"
            @source="openSource()"
          />
        </div>
        <div class="bili-side">
          <section class="up-card" aria-label="UP 主信息">
            <div class="up-card-top">
              <button
                type="button"
                class="avatar-home"
                title="打开 B 站 UP 主空间"
                :disabled="opening"
                @click="openSource(true)"
              >
                <BilibiliChannelAvatar
                  :channel-id="summary.channelId"
                  :name="summary.channelName"
                  :src="avatars[summary.channelId]"
                />
              </button>
              <div style="min-width: 0">
                <button
                  type="button"
                  class="up-name"
                  title="打开 B 站 UP 主空间"
                  :disabled="opening"
                  @click="openSource(true)"
                >
                  {{ summary.channelName }} ↗
                </button>
                <div class="muted" style="font-size: 11px">UID {{ summary.channelId }}</div>
              </div>
            </div>
            <div class="up-card-actions">
              <button
                type="button"
                :aria-pressed="summary.favorite"
                :disabled="saving"
                @click="emit('favorite', summary)"
              >
                {{ summary.favorite ? '★ 取消收藏' : '☆ 收藏' }}
              </button>
              <button type="button" :disabled="syncing || loadingHistory" @click="syncMetrics">
                {{ syncing ? '同步中…' : '同步互动' }}
              </button>
            </div>
          </section>
          <section class="parts-panel" aria-label="视频选集">
            <div class="parts-head">
              <div class="parts-head-left">
                <h3>视频选集</h3>
                <span class="parts-progress">（{{ part.part }}/{{ summary.partCount }}）</span>
              </div>
              <span class="parts-collected"
                >已采 {{ summary.collectedParts }}/{{ summary.partCount }}</span
              >
            </div>
            <div class="parts-list">
              <div
                v-for="item in detail?.parts"
                :key="item.part"
                class="part-item"
                :class="{ active: part.part === item.part }"
                :title="`P${item.part} ${item.partTitle}`"
                role="button"
                tabindex="0"
                :aria-pressed="part.part === item.part"
                @click="selectPart(item.part)"
                @keydown.enter.self.prevent="selectPart(item.part)"
                @keydown.space.self.prevent="selectPart(item.part)"
              >
                <div class="part-item-main">
                  <span class="part-num">P{{ item.part }}</span
                  ><span class="part-title">{{ item.partTitle }}</span>
                </div>
                <div class="part-item-right">
                  <span v-if="item.durationMs !== null" class="part-dur">{{
                    formatVideoDuration(item.durationMs)
                  }}</span><span v-if="item.collected" class="part-tag-done">已采</span
                  ><button
                    v-else
                    type="button"
                    class="part-collect-btn"
                    :disabled="collecting !== undefined"
                    @click.stop="collectPart(item.part)"
                  >
                    {{ collecting === item.part ? '采集中…' : '采集' }}
                  </button>
                </div>
              </div>
            </div>
          </section>
        </div>
      </div>
    </template>
    <div v-else-if="detailError" class="hint" role="alert">
      {{ detailError }} <button type="button" class="link" @click="loadDetail">重试读取</button>
    </div>
    <div v-else class="empty" role="status">正在读取逐字稿…</div>
  </article>
</template>
