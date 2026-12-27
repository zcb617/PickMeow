<script setup lang="ts">
import type { ShortPost } from '../api/library';
import ShortPostMedia from './ShortPostMedia.vue';
import { displayHandle } from './shortPostView';

defineProps<{ post: ShortPost }>();
</script>

<template>
  <div class="short-preview">
    <div v-if="post.content.text" class="post-text">{{ post.content.text }}</div>
    <div v-if="post.content.media.length" class="thumbnails" aria-label="媒体缩略图">
      <ShortPostMedia
        v-for="(kind, position) in post.content.media.slice(0, 4)"
        :key="position"
        :id="post.id"
        :depth="0"
        :position="position"
        :kind="kind"
        preview
      />
      <span v-if="post.content.media.length > 4">+{{ post.content.media.length - 4 }}</span>
    </div>
    <div v-if="post.quotes[0]" class="quote-preview">
      <div class="quote-author">
        引用 · {{ post.quotes[0].author.name }} {{ displayHandle(post.quotes[0].author.handle) }}
      </div>
      <div class="quote-text">{{ post.quotes[0].text }}</div>
      <div v-if="post.quotes[0].media.length">{{ post.quotes[0].media.length }} 项媒体</div>
    </div>
  </div>
</template>

<style scoped>
.short-preview {
  white-space: normal;
  overflow-wrap: anywhere;
}
.post-text,
.quote-text {
  display: -webkit-box;
  -webkit-box-orient: vertical;
  overflow: hidden;
  white-space: pre-wrap;
}
.post-text {
  -webkit-line-clamp: 5;
}
.thumbnails {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 4px;
  max-width: 142px;
  margin-top: 4px;
}
.quote-preview {
  margin-top: 5px;
  padding: 3px 7px;
  overflow: hidden;
  border: 1px solid var(--line);
  border-radius: 5px;
  color: var(--muted);
  font-size: 11px;
}
.quote-author {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.quote-text {
  -webkit-line-clamp: 2;
}
</style>
