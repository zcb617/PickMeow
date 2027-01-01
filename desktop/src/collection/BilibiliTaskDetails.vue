<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue';
import { bilibiliDetails, type BilibiliTask, type BilibiliTaskDetails } from '../api/bilibili';
import { formatVideoObservation as date } from '../library/videoView';
import { bilibiliTriggerName as triggerName } from './bilibiliView';
import {
  bilibiliAttemptStatus,
  bilibiliCookiesHint,
  bilibiliRestriction,
  bilibiliStatus,
  bilibiliTaskName,
  bilibiliTaskResult,
} from './bilibiliView';
const props = defineProps<{ task: BilibiliTask; busy: boolean }>();
const emit = defineEmits<{ close: []; retry: [task: BilibiliTask]; configure: [] }>();
const details = ref<BilibiliTaskDetails>();
const error = ref('');
const closeButton = ref<HTMLButtonElement>();
const restricted = computed(() => details.value?.attempts.some(a => a.restrictions.length > 0));
async function load(task: BilibiliTask, current: () => boolean) {
  error.value = '';
  try {
    const result = await bilibiliDetails(task.id);
    if (current()) details.value = result;
  } catch (e) {
    if (current()) error.value = `无法读取任务详情：${e}`;
  }
}
watch(
  () => props.task,
  (task, previous, cleanup) => {
    let stale = false;
    cleanup(() => {
      stale = true;
    });
    if (task.id !== previous?.id) details.value = undefined;
    void load(task, () => !stale);
  },
  { immediate: true },
);
onMounted(() => closeButton.value?.focus());
</script>
<template>
  <header>
    <span id="bilibili-drawer-title">B 站任务 #{{ task.id }} · {{ date(task.startedMs) }}</span
    ><button ref="closeButton" type="button" class="push" @click="emit('close')">关闭</button>
  </header>
  <div class="scroll detail-log">
    <div class="row" style="margin-bottom: 12px">
      <span class="pill" :class="task.status === 'success' ? 'ok-pill' : 'warn-pill'"
        >{{ bilibiliStatus(task) }}{{ task.resolved ? '（已解决）' : '' }}</span
      ><span>{{ bilibiliTaskResult(task) }}</span
      ><button
        v-if="task.unresolved && task.status !== 'running'"
        type="button"
        class="primary push"
        :disabled="busy"
        @click="emit('retry', task)"
      >
        补采失败项
      </button>
    </div>
    <p class="muted">
      {{ bilibiliTaskName[task.kind] }} · {{ triggerName[task.trigger]
      }}<template v-if="task.sourceTaskId !== null"> · 补采自 #{{ task.sourceTaskId }}</template
      ><template v-if="task.resolved"> · 已解决 · 原任务结果保留</template>
    </p>
    <div v-if="error" class="hint" role="alert">{{ error }}</div>
    <table v-if="details">
      <thead>
        <tr>
          <th>对象</th>
          <th>自然日范围</th>
          <th>状态</th>
          <th>结果 / 原因</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="attempt in details.attempts" :key="attempt.sequence">
          <td>
            {{ attempt.target.name
            }}<small v-if="attempt.target.channelId"> (UID {{ attempt.target.channelId }})</small
            ><small v-if="attempt.target.videoId"> · {{ attempt.target.videoId }}</small
            ><small v-if="attempt.target.automaticRetry"> · 自动重试</small>
          </td>
          <td class="nowrap">
            {{
              attempt.target.window
                ? `${attempt.target.window.fromDate} ~ ${attempt.target.window.toDate}`
                : '—'
            }}
          </td>
          <td class="nowrap">
            <span :class="attempt.result.status === 'success' ? 'ok' : 'danger'">{{
              bilibiliAttemptStatus(attempt)
            }}</span><small v-if="attempt.resolved" class="ok"> 已解决</small>
          </td>
          <td>
            <div>
              {{
                attempt.target.stage === 'metrics'
                  ? '互动更新'
                  : `新增单视频 ${attempt.result.added} 条 · 多 P 占位 ${attempt.result.placeholdersAdded} 条`
              }}
            </div>
            <div v-if="attempt.result.reason" class="warn" style="margin-top: 4px">
              {{ attempt.result.reason }}
            </div>
            <div v-for="(failure, i) in attempt.result.failures" :key="i" class="warn">
              {{ failure.videoId }} · {{ failure.reason }}
            </div>
            <div v-for="(event, i) in attempt.restrictions" :key="i" class="warn">
              {{ date(event.atMs) }} · {{ bilibiliRestriction(event.reason) }} ·
              {{ event.paused ? '自动重试次数已用完，任务已暂停' : '等待自动重试' }}
            </div>
          </td>
        </tr>
      </tbody>
    </table>
    <div v-else-if="!error" class="empty" role="status">正在读取 UP 主和视频明细…</div>
    <p v-if="task.error" class="warn">{{ task.error }}</p>
    <div v-if="restricted" class="hint warn">
      {{ bilibiliCookiesHint
      }}<button type="button" class="link" @click="emit('configure')">采集配置</button>
    </div>
  </div>
</template>
