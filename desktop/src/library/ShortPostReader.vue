<script setup lang="ts">
import { computed } from 'vue';
import type { ShortPost } from '../api/library';
import ShortPostMedia from './ShortPostMedia.vue';
import { displayHandle } from './shortPostView';

const props = defineProps<{ post: ShortPost; published: string | null }>();
const contents = computed(() => [props.post.content, ...props.post.quotes]);
</script>

<template>
  <section class="short-reader" aria-label="推文预览">
    <header>
      <strong
        >{{ post.content.author.name }} {{ displayHandle(post.content.author.handle) }}</strong
      >
      <span>{{ published?.slice(0, 16).replace('T', ' ') ?? '时间未知' }}</span>
    </header>
    <div class="short-reader-body">
      <p v-if="post.reposters.length" class="reposters">
        转发者：{{ post.reposters.map(a => a.name || displayHandle(a.handle)).join('、') }}
      </p>
      <article
        v-for="(content, depth) in contents"
        :key="depth"
        :class="{ quote: depth > 0 }"
        :aria-label="depth ? '引用推文' : '推文正文'"
      >
        <strong v-if="depth" class="quote-author">
          引用 · {{ content.author.name }} {{ displayHandle(content.author.handle) }}
        </strong>
        <p v-if="content.text" class="post-text">{{ content.text }}</p>
        <ShortPostMedia
          v-for="(kind, position) in content.media"
          :key="position"
          :id="post.id"
          :depth="depth"
          :position="position"
          :kind="kind"
          :preview="false"
        />
      </article>
    </div>
  </section>
</template>

<style scoped>
.short-reader {
  display: flex;
  flex-direction: column;
  flex: 1;
  min-height: 0;
  min-width: 0;
}
header {
  flex: 0 0 auto;
  height: auto;
  min-height: 39px;
  flex-wrap: wrap;
  gap: 2px 8px;
  padding-block: 6px;
  overflow-wrap: anywhere;
}
header strong {
  color: var(--text);
}
.short-reader-body {
  overflow: auto;
  padding: 12px var(--page-gutter) 20px;
}
.post-text {
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  margin: 0;
  font-size: 15px;
}
.short-reader-body article {
  display: grid;
  gap: 12px;
}
.quote {
  margin-top: 12px;
  padding: 12px;
  border: 1px solid var(--line);
  border-radius: 6px;
}
.quote-author,
.reposters {
  color: var(--muted);
  overflow-wrap: anywhere;
}
.reposters {
  margin: 0 0 8px;
}
</style>
