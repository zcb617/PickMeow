<script setup lang="ts">
import XReplies from './XReplies.vue';
import { ref, watch } from 'vue';
import { getArticle, openSource, type Article, type Row } from '../api/library';
import ArticleText from './ArticleText.vue';
import ArticleVideo from './ArticleVideo.vue';
import FavoriteButton from './FavoriteButton.vue';
import LocalImage from './LocalImage.vue';

const props = defineProps<{ row: Row; saving: boolean }>();
const emit = defineEmits<{ favorite: [] }>();
const detail = ref<Article>();
const error = ref('');
const sourceBusy = ref(false);
const sourceError = ref('');

watch(
  [() => props.row.id, () => props.row.title, () => props.row.state, () => props.row.missing],
  async ([id], _, onCleanup) => {
    let current = true;
    onCleanup(() => (current = false));
    detail.value = undefined;
    error.value = '';
    try {
      const article = await getArticle(id);
      if (current) detail.value = article;
    } catch (e) {
      if (current) error.value = String(e);
    }
  },
  { immediate: true },
);

async function openOriginal() {
  sourceBusy.value = true;
  sourceError.value = '';
  try {
    await openSource(props.row.id);
  } catch (e) {
    sourceError.value = `无法打开原帖：${e}`;
  } finally {
    sourceBusy.value = false;
  }
}
</script>

<template>
  <article class="scroll" aria-label="文章预览" tabindex="0">
    <div class="reading">
      <div class="row">
        <span class="muted">{{
          `${row.author}　${row.published?.slice(0, 16).replace('T', ' ') ?? '发布时间未知'}`
        }}</span>
        <FavoriteButton
          in-favorites
          label
          :saved="row.favorite"
          :busy="saving"
          @toggle="emit('favorite')"
        />
      </div>
      <h2>{{ detail?.title ?? row.title }}</h2>
      <div class="body">
        <template v-if="detail">
          <LocalImage :id="row.id" position="cover" />
          <template v-for="(block, index) in detail.blocks" :key="index">
            <ArticleText
              v-if="block.kind === 'text' && block.format?.length"
              :lines="block.format"
            />
            <p v-else-if="block.kind === 'text'" style="white-space: pre-wrap">{{ block.text }}</p>
            <p v-else-if="block.kind === 'image' && block.missing">图片 · {{ block.missing }}</p>
            <LocalImage v-else-if="block.kind === 'image'" :id="row.id" :position="index" />
            <ArticleVideo
              v-else-if="block.kind === 'video' && (!block.missing || block.onlineVideoUrl)"
              :id="row.id"
              :position="index"
              :missing="block.missing"
              :online-video-url="block.onlineVideoUrl"
              :source-busy="sourceBusy"
              @open-original="openOriginal"
            />
            <p v-else-if="block.kind === 'video'">视频 · {{ block.missing }}</p>
          </template>
          <p
            v-if="detail.excerpt && !detail.blocks.some(block => block.kind === 'text')"
            style="white-space: pre-wrap"
          >
            {{ detail.excerpt }}
          </p>
          <XReplies :id="row.id" />
        </template>
        <p v-else-if="error" role="alert">{{ error }}</p>
        <p v-else role="status">正在读取正文…</p>
        <p v-if="sourceError" role="alert">{{ sourceError }}</p>
      </div>
    </div>
  </article>
</template>
