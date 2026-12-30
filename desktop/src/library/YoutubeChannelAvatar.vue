<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import type { YoutubeVideo } from '../api/youtube';
import { youtubeChannelAvatar } from './youtubeVideoView';

const props = defineProps<{ video: YoutubeVideo; src?: string }>();
const fallback = computed(() =>
  youtubeChannelAvatar(props.video.channelId, props.video.channelName),
);
const failed = ref(false);
watch(
  () => props.src,
  () => {
    failed.value = false;
  },
);
</script>

<template>
  <img v-if="src && !failed" class="avatar" :src="src" alt="" @error="failed = true" />
  <span v-else class="avatar" :style="{ background: fallback.background }" aria-hidden="true">{{
    fallback.initial
  }}</span>
</template>
