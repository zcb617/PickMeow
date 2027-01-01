<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue';
import {
  bilibiliDetails,
  bilibiliHistory,
  controlBilibiliRun,
  getBilibiliVideo,
  type BilibiliAction,
  type BilibiliTask,
  type BilibiliTaskDetails,
  type BilibiliCollectRequest,
} from '../api/bilibili';
import { collectionSettings, type CollectionSettings } from '../api/browser';
import { listFollows } from '../api/accounts';
import { collectContent, type CollectRequest } from '../api/collection';
import { formatVideoObservation as date } from '../library/videoView';
import { bilibiliTriggerName as triggerName } from './bilibiliView';
import {
  bilibiliCookiesHint,
  bilibiliScheduleSummary,
  bilibiliStatus,
  bilibiliTaskName,
  bilibiliTaskResult,
} from './bilibiliView';
import SelectBox from '../SelectBox.vue';
import DatePicker from './DatePicker.vue';
import BilibiliTaskDetailsView from './BilibiliTaskDetails.vue';
import BilibiliTaskRun from './BilibiliTaskRun.vue';

const props = defineProps<{
  tab: 'current' | 'history' | 'settings';
  active: boolean;
  connected: boolean;
}>();
const emit = defineEmits<{
  collect: [];
  history: [];
  changed: [];
  collected: [id: string, notice?: string];
  badge: [text: string];
  configure: [];
}>();
const rows = ref<BilibiliTask[]>([]);
const settings = ref<CollectionSettings>();
const enabled = ref<number>();
const error = ref('');
const readError = ref('');
const scheduleError = ref('');
const running = computed(
  () =>
    rows.value.find(task => task.status === 'running' && task.kind !== 'metrics') ??
    rows.value.find(task => task.status === 'running'),
);
const records = computed(() => rows.value.filter(task => task.status !== 'running'));
const pending = computed(() => records.value.find(task => task.unresolved > 0));
const pendingScheduled = computed(() =>
  records.value.find(task => task.unresolved > 0 && task.trigger === 'scheduled'),
);
const liveDetails = ref<BilibiliTaskDetails>();
const submitted = ref<{ title: string; started: number; url?: string }>();
const busy = computed(() => !!running.value || !!submitted.value);
const controlPending = ref<BilibiliAction>();
const drawer = ref<HTMLDialogElement>();
const selectedId = ref<number>();
const selected = computed(() => rows.value.find(task => task.id === selectedId.value));
const lastResult = ref<{ taskId: number; text: string; videoId?: string }>();
let generation = 0;
let disposed = false;
async function refresh() {
  const token = ++generation;
  try {
    const list = await bilibiliHistory();
    if (token !== generation) return;
    rows.value = list;
    const live =
      list.find(task => task.status === 'running' && task.kind !== 'metrics') ??
      list.find(task => task.status === 'running');
    const details = live ? await bilibiliDetails(live.id) : undefined;
    if (token === generation) {
      liveDetails.value = details;
      readError.value = '';
    }
  } catch (e) {
    if (token === generation) readError.value = `读取 B 站任务失败：${e}`;
  }
}
async function loadPlan() {
  try {
    const [config, follows] = await Promise.all([collectionSettings(), listFollows()]);
    if (disposed) return;
    settings.value = config;
    enabled.value = follows.filter(a => a.platform === 'bilibili' && a.enabled).length;
  } catch (e) {
    if (!disposed) error.value = `无法读取 B 站定时配置：${e}`;
  }
}
function changed(message?: string | null) {
  scheduleError.value = message ?? '';
  void refresh();
  emit('changed');
}
async function control(action: BilibiliAction) {
  if (!running.value || controlPending.value) return;
  controlPending.value = action;
  error.value = '';
  try {
    await controlBilibiliRun(running.value.id, action);
    await refresh();
  } catch (e) {
    error.value = String(e);
  } finally {
    controlPending.value = undefined;
  }
}
async function run(request: BilibiliCollectRequest | Extract<CollectRequest, { mode: 'link' }>) {
  if (submitted.value) {
    error.value = '已有 B 站任务正在执行。';
    return;
  }
  if (!props.connected) {
    error.value = '无法接收采集进度，未发起任务。';
    return;
  }
  drawer.value?.close();
  error.value = '';
  lastResult.value = undefined;
  submitted.value = {
    title:
      request.mode === 'bilibiliRetry'
        ? `补采 #${request.taskId}`
        : request.mode === 'link'
          ? '手动 · 粘贴链接'
          : '手动 · 按 UP 主采集',
    started: Date.now(),
    url: request.mode === 'link' ? request.url : undefined,
  };
  try {
    const result = await collectContent(request, () => {});
    if (disposed) return;
    if (result.mode !== 'bilibili') throw new Error('采集结果平台不匹配');
    let text =
      result.status === 'success'
        ? '采集完成，详情已归入历史记录。'
        : '采集未全部完成，请查看任务详情。';
    if (result.status === 'success' && result.videoId) {
      const bvid = result.videoId.split('_p')[0];
      const detail = await getBilibiliVideo(bvid);
      if (
        detail.summary.partCount > 1 &&
        request.mode === 'link' &&
        !new URL(request.url).searchParams.has('p') &&
        !result.videoId.includes('_p')
      ) {
        text = '识别为多 P 选集视频（未指定分集），已更新占位卡片，请在右侧选集列表按需单集采集';
      } else if (detail.summary.partCount > 1) {
        const part = detail.parts.find(p => p.videoId === result.videoId)?.part ?? 1;
        text = result.existing
          ? `P${part} 已归档，已直接打开（不重复转写）`
          : `P${part} 逐字稿采集完成`;
      } else text = result.existing ? '该视频已归档，已直接打开（不重复转写）' : '视频逐字稿已入库';
      emit('collected', result.videoId, text);
    }
    lastResult.value = { taskId: result.taskId, text, videoId: result.videoId ?? undefined };
    emit('changed');
  } catch (e) {
    if (!disposed) error.value = String(e);
  } finally {
    await refresh();
    if (!disposed) submitted.value = undefined;
  }
}
function inspect(task: BilibiliTask) {
  selectedId.value = task.id;
  drawer.value?.showModal();
}
function retry(task: BilibiliTask) {
  void run({ mode: 'bilibiliRetry', taskId: task.id });
}
function configure() {
  drawer.value?.close();
  emit('configure');
}
const kind = ref('');
const trigger = ref('');
const state = ref('');
const day = ref('');
const kindOptions = [
  { value: '', label: '全部任务类型' },
  ...Object.entries(bilibiliTaskName).map(([value, label]) => ({ value, label })),
];
const triggerOptions = [
  { value: '', label: '全部触发方式' },
  ...Object.entries(triggerName).map(([value, label]) => ({ value, label })),
];
const stateOptions = [
  { value: '', label: '全部状态' },
  ...['成功', '部分失败', '失败', '已中断', '已跳过', '已终止'].map(label => ({
    value: label,
    label,
  })),
];
const filtered = computed(() =>
  records.value.filter(
    task =>
      (!kind.value || task.kind === kind.value) &&
      (!trigger.value || task.trigger === trigger.value) &&
      (!state.value || bilibiliStatus(task) === state.value) &&
      (!day.value ||
        new Date(task.startedMs).setHours(0, 0, 0, 0) === +new Date(`${day.value}T00:00:00`)),
  ),
);
const badge = computed(() =>
  busy.value
    ? liveDetails.value?.run?.phase === 'paused'
      ? '已暂停'
      : 'B 站采集中'
    : scheduleError.value
      ? 'B 站定时异常'
      : pending.value
        ? `${records.value.filter(task => task.unresolved).length} 待处理`
        : '',
);
watch(badge, value => emit('badge', value), { immediate: true });
watch(
  () => props.active,
  active => {
    if (active) {
      void refresh();
      void loadPlan();
    } else lastResult.value = undefined;
  },
);
onMounted(() => {
  void refresh();
  void loadPlan();
});
onUnmounted(() => {
  disposed = true;
  generation++;
});
defineExpose({ refresh, changed, run, busy });
</script>

<template>
  <div v-if="error || readError || scheduleError" v-show="active" class="retry-banner" role="alert">
    <span>{{ error || readError || scheduleError }}</span><button type="button" @click="refresh">
      重试读取
    </button>
  </div>
  <template v-if="tab === 'current'">
    <BilibiliTaskRun
      v-if="busy"
      :task="running"
      :details="liveDetails"
      :submitted="submitted"
      :action="controlPending"
      :connected="connected"
      @control="control"
    />
    <template v-else>
      <div v-if="pendingScheduled || pending" class="retry-banner">
        <span
          >最近一次 B 站{{ pendingScheduled ? '定时' : '' }}采集有
          {{ (pendingScheduled ?? pending)?.unresolved }}
          {{
            (pendingScheduled ?? pending)?.kind === 'channels' ? '个 UP 主' : '项'
          }}未完成，待处理。</span
        ><button type="button" @click="inspect((pendingScheduled ?? pending)!)">查看并补采</button>
      </div>
      <div v-if="lastResult" class="hint" role="status">
        {{ lastResult.text
        }}<button
          type="button"
          class="link"
          @click="
            selectedId = lastResult.taskId;
            drawer?.showModal();
          "
        >
          查看详情
        </button>
      </div>
      <div class="idle">
        <div class="idle-icon" aria-hidden="true">
          <svg
            width="22"
            height="22"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.8"
          >
            <circle cx="12" cy="12" r="9" />
            <path d="M12 7v5l3 2" />
          </svg>
        </div>
        <h2>当前没有运行中的 B 站采集任务</h2>
        <p>普通单视频自动获取逐字稿；多 P 视频选集仅保存元数据与封面占位，不自动转写。</p>
        <div class="idle-actions">
          <button type="button" class="primary" :disabled="!connected" @click="emit('collect')">
            ＋ 发起采集</button
          ><button type="button" @click="emit('history')">查看历史记录</button>
        </div>
        <div class="idle-foot">
          定时计划：{{ bilibiliScheduleSummary(settings?.plan.bilibili) }} · 已启用
          {{ enabled ?? '—' }} 个 UP 主 · Cookies：{{
            settings ? (settings.bilibiliCookieName ?? '未配置') : '读取中…'
          }}
        </div>
      </div>
    </template>
  </template>
  <template v-else-if="tab === 'history'">
    <div class="bar" style="padding-block: 8px">
      <span class="muted">共 {{ records.length }} 条 B 站任务记录</span
      ><button type="button" class="primary push" :disabled="!connected" @click="emit('collect')">
        ＋ 发起采集
      </button>
    </div>
    <div class="bar history-tools">
      <SelectBox v-model="kind" label="任务类型" :options="kindOptions" />
      <SelectBox v-model="trigger" label="触发方式" :options="triggerOptions" />
      <SelectBox v-model="state" label="状态" :options="stateOptions" />
      <DatePicker v-model="day" />
      <button
        v-if="kind || trigger || state || day"
        type="button"
        @click="kind = trigger = state = day = ''"
      >
        清空筛选
      </button>
    </div>
    <div class="scroll">
      <table class="history" aria-label="B 站任务记录">
        <thead>
          <tr>
            <th style="width: 168px">执行时间</th>
            <th style="width: 110px">任务类型</th>
            <th style="width: 74px">触发</th>
            <th style="width: 98px">状态</th>
            <th>执行结果</th>
            <th style="width: 140px">操作</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="task in filtered" :key="task.id">
            <td>{{ date(task.startedMs) }}</td>
            <td>{{ bilibiliTaskName[task.kind] }}</td>
            <td>{{ triggerName[task.trigger] }}</td>
            <td>
              <span class="pill" :class="task.status === 'success' ? 'ok-pill' : 'warn-pill'">{{
                bilibiliStatus(task)
              }}</span>
              <small v-if="task.resolved" class="ok">已解决</small>
            </td>
            <td>
              {{ bilibiliTaskResult(task)
              }}<template v-if="task.sourceTaskId !== null">
                · 补采自 #{{ task.sourceTaskId }}</template
              >
            </td>
            <td>
              <div class="buttons">
                <button type="button" @click="inspect(task)">详情</button
                ><button
                  v-if="task.unresolved"
                  type="button"
                  :disabled="busy || !connected"
                  @click="retry(task)"
                >
                  补采
                </button>
              </div>
            </td>
          </tr>
          <tr v-if="!filtered.length">
            <td colspan="6" class="empty">
              {{ records.length ? '没有符合筛选条件的任务。' : '暂无历史记录。' }}
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  </template>
  <Teleport to="body"
    ><dialog
      ref="drawer"
      class="bilibili-drawer drawer"
      aria-labelledby="bilibili-drawer-title"
      @close="selectedId = undefined"
    >
      <BilibiliTaskDetailsView
        v-if="selected"
        :task="selected"
        :busy="busy || !connected"
        @close="drawer?.close()"
        @retry="retry"
        @configure="configure"
      /></dialog
  ></Teleport>
</template>
