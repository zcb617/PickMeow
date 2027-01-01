<script setup lang="ts">
import { ref, watch } from 'vue';
import { listXReplies } from '../api/library';
import { displayDate, displayHandle } from './shortPostView';

const props = defineProps<{ id: string }>();
const replies = ref<Awaited<ReturnType<typeof listXReplies>>>();
const failed = ref(false);
const revision = ref(0);
watch(
  () => [props.id, revision.value] as const,
  async ([id], _, onCleanup) => {
    let current = true;
    onCleanup(() => {
      current = false;
    });
    replies.value = undefined;
    failed.value = false;
    try {
      const result = await listXReplies(id);
      if (current) replies.value = result;
    } catch {
      if (current) failed.value = true;
    }
  },
  { immediate: true },
);
</script>

<template>
  <section class="x-replies" aria-label="评论">
    <div class="heading">
      <strong>评论</strong>
      <span v-if="replies?.posts.length">已保存 {{ replies.posts.length }} 条</span>
      <button type="button" title="重新读取本地评论" @click="revision++">刷新</button>
    </div>
    <div v-if="failed" role="alert">读取本地评论失败，请刷新重试。</div>
    <div v-else-if="!replies" role="status">正在读取评论…</div>
    <template v-else>
      <div v-if="replies.success === null">尚未采集评论</div>
      <div v-else-if="!replies.success" role="status">
        {{
          replies.posts.length
            ? '最近一次采集失败，以下是此前保存的评论。'
            : '最近一次采集失败，暂无已保存的评论。'
        }}
      </div>
      <div v-else-if="!replies.posts.length">本次未采集到评论</div>
      <div v-for="reply in replies.posts" :key="reply.id" class="reply">
        <div class="byline">
          <strong v-if="reply.name">{{ reply.name }}</strong>
          <span>{{ displayHandle(reply.handle) }}</span>
          <time>{{ displayDate(reply.publishedMs)?.slice(0, 16).replace('T', ' ') }}</time>
        </div>
        <div v-if="reply.replyingTo">回复 {{ displayHandle(reply.replyingTo) }}</div>
        <div class="content">{{ reply.text || '（无文字内容）' }}</div>
      </div>
    </template>
  </section>
</template>

<style scoped>
.x-replies {
  margin-top: 24px;
  border-top: 1px solid var(--line);
  color: var(--muted);
  font-size: 13px;
  line-height: 1.6;
  overflow-wrap: anywhere;
}
.heading,
.byline {
  display: flex;
  align-items: baseline;
  gap: 4px 8px;
  flex-wrap: wrap;
}
.heading {
  padding: 12px 0;
}
.heading button,
time {
  margin-left: auto;
}
.heading strong {
  font-size: 16px;
}
strong,
.content {
  color: var(--text);
}
.reply {
  border-top: 1px solid var(--line);
  padding: 12px 0;
}
.content {
  white-space: pre-wrap;
  font-size: 15px;
  margin-top: 4px;
}
</style>
