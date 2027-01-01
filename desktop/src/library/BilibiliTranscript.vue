<script setup lang="ts">
import { computed } from 'vue';
import type { BilibiliPart } from '../api/bilibili';
import { formatVideoDuration, videoSegmentTiming, videoTranscriptLines } from './videoView';
const props = defineProps<{
  part: BilibiliPart;
  multi: boolean;
  collecting: boolean;
  busy: boolean;
}>();
const emit = defineEmits<{ collect: []; source: [] }>();
const lines = computed(() =>
  videoTranscriptLines(props.part.transcript ?? '', props.part.segments),
);
</script>
<template>
  <div class="transcript-section">
    <div class="transcript-head">
      <h3>{{ multi ? `P${part.part} · ${part.partTitle}` : '逐字稿' }}</h3>
      <span class="pill" :class="part.collected ? 'ok-pill' : 'muted-pill'">{{
        part.collected ? `已采集${part.language ? ` · ${part.language}` : ''}` : '未采集'
      }}</span>
      <small v-if="multi && part.durationMs !== null" class="push"
        >时长 {{ formatVideoDuration(part.durationMs) }}</small
      >
    </div>
    <div v-if="part.collected" class="transcript-body" role="region" aria-label="逐字稿原文">
      <p v-for="(line, index) in lines" :key="index">
        <span class="stamp-text"
          ><template v-for="(segment, i) in line.segments" :key="i"
            ><time
              v-if="segment.startMs !== null"
              :datetime="`PT${segment.startMs / 1000}S`"
              :title="videoSegmentTiming(segment)"
              >{{ formatVideoDuration(segment.startMs)
              }}<template v-if="segment.startMs % 1000"
                >.{{ String(segment.startMs % 1000).padStart(3, '0') }}</template
              ></time
            ><br v-if="i + 1 < line.segments.length" /></template
        ></span>
        <span style="white-space: pre-wrap">{{ line.text }}</span>
      </p>
    </div>
    <div v-else class="uncollected-box">
      <h4>该分集尚未采集逐字稿</h4>
      <p>
        定时与按 UP 主采集默认跳过多 P 选集，仅保留占位目录。如需阅读或供 AI
        检索，可单独采集这一集。
      </p>
      <div class="buttons">
        <button type="button" class="primary" :disabled="busy" @click="emit('collect')">
          {{ collecting ? '正在采集此集…' : `采集此集（P${part.part}）` }}
        </button>
        <button type="button" @click="emit('source')">在 B 站观看此集 ↗</button>
      </div>
    </div>
  </div>
</template>
