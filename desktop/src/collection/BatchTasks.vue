<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue';
import {
  browserSettings,
  collectionAccounts,
  collectionSettings,
  stopAuthor,
  type Account,
  type SchedulePlan,
} from '../api/browser';
import {
  batchDetails,
  batchHistory,
  shortPostHistory,
  shortPostDetails,
  shortPostScreenshot,
  type PostTask,
  type PostAuthorRecord,
  collectBatch,
  controlBatch,
  repairBatchMedia,
  watchBatch,
  type Attempt,
  type BatchAction,
  type BatchEvent,
  type BatchHistory,
  type BatchMediaProgress,
  type BatchRecord,
  type LiveAttempt,
  type Operation,
} from '../api/batch';
import {
  collectContent,
  type CollectionKind,
  type CollectRequest,
  type AuthorProgress,
  type AuthorReport,
} from '../api/collection';
import { CommandResponseError } from '../api/response';
import CollectModal, { type CollectOptions, type CollectSelection } from './CollectModal.vue';
import { listFollows, type Platform } from '../api/accounts';
import {
  controlYoutube,
  youtubeDetails,
  youtubeHistory,
  type YoutubeAction,
  type YoutubeTask,
  type YoutubeTaskDetails,
} from '../api/youtube';
import YoutubeTaskDetailsView from './YoutubeTaskDetails.vue';
import YoutubeTaskRun from './YoutubeTaskRun.vue';
import BilibiliIcon from '../library/BilibiliIcon.vue';
import BilibiliTaskPanel from './BilibiliTaskPanel.vue';
import { isBilibiliLink } from './bilibiliView';
import {
  linkDisplayPlatform,
  youtubeChannelAttempts,
  youtubeRunTitle,
  youtubeScheduleSummary,
  youtubeTaskResult,
  youtubeTaskStatusLabel,
} from './youtubeView';
import BrowserSettings from './BrowserSettings.vue';
import MetricLog from './MetricLog.vue';
import BatchAttempts from './BatchAttempts.vue';
import FailureScreenshot from './FailureScreenshot.vue';
import RepairStatus from '../library/RepairStatus.vue';
import HistoryList from './BatchHistory.vue';
import {
  browserName,
  batchStatusName,
  postResult,
  counts,
  date,
  duration,
  missingMedia,
  operationResult,
  paywallTotal,
  status,
  taskName,
  taskType,
  triggerName,
} from './batchView';

type CompletedRun =
  | {
      kind: 'batch';
      trigger: BatchRecord['trigger'];
      specified: boolean;
      browser: string;
      total: number;
      success: number;
      failed: number;
      added: number;
      started: number;
      ended: number;
      aborted: boolean;
      percent: number;
      logs: LiveAttempt[];
      review: BatchRecord['review'];
    }
  | {
      kind: 'author';
      handle: string;
      name: string;
      browser: string;
      started: number;
      ended: number;
      report: AuthorReport;
    };

const props = defineProps<{ active: boolean; singleRepair: boolean }>();
const emit = defineEmits<{
  updated: [];
  postsChanged: [];
  youtubeChanged: [];
  youtubeCollected: [id: string, notice?: string];
  bilibiliChanged: [];
  platformChanged: [platform: Platform];
  bilibiliCollected: [id: string, notice?: string];
  article: [id: string];
  collected: [id: string, content: CollectionKind, notice: string];
  badge: [text: string];
  archiveBrowserWaiting: [waiting: boolean];
  repairing: [running: boolean];
}>();

const modal = ref<InstanceType<typeof CollectModal>>();
const mediaTask = ref<{ id: number; event?: BatchMediaProgress }>();
const mediaMessage = ref('');
const tab = ref<'current' | 'history' | 'settings'>('current');
const platform = ref<Platform>('x');
watch(platform, value => emit('platformChanged', value));
const platforms = { x: 'X', youtube: 'YouTube', bilibili: 'B 站' } as const;
const bilibiliPanel = ref<InstanceType<typeof BilibiliTaskPanel>>();
const bilibiliBadge = ref('');
const bilibiliChannels = ref<{ enabled: number; total: number }>();
const prototypeTasks = computed(
  () => props.active && (platform.value !== 'x' || tab.value === 'settings'),
);
const showingYoutubeCurrent = computed(
  () => props.active && platform.value === 'youtube' && tab.value === 'current',
);
type YoutubeRequest = Extract<
  CollectRequest,
  { mode: 'youtubeChannels' | 'youtubeRetry' | 'link' }
>;
type YoutubeCollectResult = Extract<
  Awaited<ReturnType<typeof collectContent>>,
  { mode: 'youtube' }
>;
const youtubeRows = ref<YoutubeTask[]>();
const youtubeRecords = computed(
  () => youtubeRows.value?.filter(task => task.status !== 'running') ?? [],
);
const youtubeRunning = computed(() => {
  const running = youtubeRows.value?.filter(task => task.status === 'running');
  return running?.find(task => task.kind !== 'metrics') ?? running?.[0];
});
const youtubePending = computed(() => youtubeRecords.value.find(task => task.unresolved > 0));
const youtubeSubmission = ref<{ title: string; url?: string; started: number }>();
const youtubeControlPending = ref<YoutubeAction>();
const youtubeBusy = computed(() => !!youtubeRunning.value || !!youtubeSubmission.value);
const youtubeSelectedId = ref<number>();
const youtubeSelected = computed(() =>
  youtubeRows.value?.find(task => task.id === youtubeSelectedId.value),
);
const youtubeCompletedId = ref<number>();
const youtubeCompleted = computed(() =>
  youtubeRecords.value.find(task => task.id === youtubeCompletedId.value),
);
const youtubeResult = ref<YoutubeCollectResult>();
const youtubeCompletedVideo = computed(() => {
  const result = youtubeResult.value;
  return result?.status === 'success' && result.taskId === youtubeCompletedId.value
    ? result.videoId
    : null;
});
const youtubeScheduleError = ref('');
const youtubeReadError = ref('');
const youtubeError = ref('');
const youtubeChannels = ref<{ enabled: number; total: number }>();
const youtubeConfigError = ref('');
const youtubeProgressError = ref('');
const youtubeHandles = ref(new Map<number, string>());
const youtubeFocus = computed(() =>
  showingYoutubeCurrent.value
    ? (youtubeRunning.value ??
      (youtubeSubmission.value ? undefined : (youtubeCompleted.value ?? youtubePending.value)))
    : undefined,
);
const youtubeFocusDetails = ref<YoutubeTaskDetails>();
const youtubeCurrentDetails = computed(() =>
  youtubeFocusDetails.value?.task.id === youtubeFocus.value?.id
    ? youtubeFocusDetails.value
    : undefined,
);
const youtubeAttempts = computed(() => youtubeCurrentDetails.value?.attempts ?? []);
const youtubePendingNames = computed(() =>
  youtubeChannelAttempts(
    youtubeAttempts.value.filter(
      ({ result, resolved }) =>
        !resolved && ['partial', 'failed', 'interrupted'].includes(result.status),
    ),
  ).map(({ target }) => {
    const handle =
      target.accountId === null ? undefined : youtubeHandles.value.get(target.accountId);
    return handle ? `@${handle}` : target.name;
  }),
);
watch(youtubeFocus, async (task, _, cleanup) => {
  let stale = false;
  cleanup(() => {
    stale = true;
  });
  youtubeProgressError.value = '';
  if (!task) return;
  try {
    const progress = await youtubeDetails(task.id);
    if (!stale) youtubeFocusDetails.value = progress;
  } catch (e) {
    if (!stale) youtubeProgressError.value = `读取 YouTube 任务详情失败：${e}`;
  }
});

async function controlYoutubeRun(action: YoutubeAction) {
  const task = youtubeRunning.value;
  if (!task || youtubeControlPending.value) return;
  youtubeControlPending.value = action;
  youtubeError.value = '';
  try {
    await controlYoutube(task.id, action);
    await refreshYoutube();
  } catch (e) {
    youtubeError.value = String(e);
  } finally {
    youtubeControlPending.value = undefined;
  }
}
let youtubeVersion = 0;
let youtubeDirty = false;
async function refreshYoutube() {
  const version = ++youtubeVersion;
  try {
    const tasks = await youtubeHistory();
    if (version !== youtubeVersion) return;
    const previous = youtubeRows.value;
    const latest = tasks.find(task => task.id === youtubeRunning.value?.id) ?? tasks[0];
    if (previous && latest && latest.status !== 'running') {
      const prior = previous.find(task => task.id === latest.id);
      if (!prior || prior.status === 'running') {
        youtubeDirty = true;
        if (showingYoutubeCurrent.value) youtubeCompletedId.value = latest.id;
      }
    }
    youtubeRows.value = tasks;
    youtubeReadError.value = '';
    if (youtubeDirty && !youtubeRunning.value) {
      youtubeDirty = false;
      emit('youtubeChanged');
    }
  } catch (e) {
    if (version === youtubeVersion) youtubeReadError.value = `读取 YouTube 任务失败：${e}`;
  }
}

async function runYoutube(request: YoutubeRequest) {
  if (!connected.value) {
    youtubeError.value = '无法接收采集进度，未发起任务。';
    return;
  }
  if (
    youtubeSubmission.value ||
    (youtubeRunning.value && youtubeRunning.value.kind !== 'metrics')
  ) {
    youtubeError.value = '已有 YouTube 任务正在执行。';
    return;
  }
  drawer.value?.close();
  selectPlatform('youtube');
  tab.value = 'current';
  youtubeCompletedId.value = undefined;
  youtubeResult.value = undefined;
  youtubeError.value = '';
  youtubeSubmission.value = {
    title:
      request.mode === 'youtubeRetry'
        ? `重试 · 补采 #${request.taskId}`
        : request.mode === 'link'
          ? '手动 · 粘贴链接'
          : '手动 · 按频道采集',
    url: request.mode === 'link' ? request.url : undefined,
    started: Date.now(),
  };
  try {
    const result = await collectContent(request, () => {});
    if (result.mode === 'youtube') {
      youtubeResult.value = result;
      if (showingYoutubeCurrent.value) youtubeCompletedId.value = result.taskId;
      youtubeDirty = true;
    } else if (result.mode === 'link') showCollectedLink(result);
  } catch (e) {
    youtubeError.value =
      e instanceof CommandResponseError &&
      request.mode === 'link' &&
      !linkDisplayPlatform(request.url)
        ? '请输入有效的 YouTube 视频链接。'
        : String(e);
  } finally {
    await refreshYoutube();
    youtubeSubmission.value = undefined;
  }
}

const history = ref<BatchHistory>({ records: [], pending: [], prior: [], operations: [] });
const postId = ref<number>();
const posts = ref<PostTask[]>([]);
const livePost = computed(() => posts.value.find(task => task.status === 'running'));
const postHistory = computed(() => posts.value.filter(task => task.status !== 'running'));
const postScheduleError = ref('');
const postReadError = ref('');
let postVersion = 0;
let postsChanged = false;
async function refreshPosts() {
  const version = ++postVersion;
  try {
    const tasks = await shortPostHistory(tab.value !== 'history' && !postId.value);
    if (version !== postVersion) return;
    posts.value = tasks;
    if (postsChanged && !livePost.value) {
      postsChanged = false;
      emit('postsChanged');
    }
    postReadError.value = '';
  } catch (e) {
    if (version === postVersion) postReadError.value = '读取短文任务失败：' + e;
  }
}
const records = computed(() => history.value.records.filter(r => r.state !== 'running'));
const latest = computed(() => records.value[0]);
const roster = ref<Account[]>([]);
const browser = ref('');
const plan = ref<SchedulePlan>();
const now = ref(Date.now());
const nextSlot = computed(() => {
  if (!plan.value?.enabled || !plan.value.scope.includes('Articles')) return '';
  const slots = plan.value.times.map(time => {
    const at = new Date(now.value);
    const [h, m] = time.split(':').map(Number);
    at.setHours(h, m, 0, 0);
    if (+at <= now.value) at.setDate(at.getDate() + 1);
    return +at;
  });
  return slots.length ? date(Math.min(...slots)) : '';
});
const scheduleSummary = computed(() => {
  const parts = nextSlot.value ? [`下次长文：${nextSlot.value}`] : [];
  if (plan.value?.post.enabled && plan.value.scope.includes('post')) {
    const { interval, unit } = plan.value.post;
    parts.push(`短文：每隔 ${interval} ${unit === 'minutes' ? '分钟' : '小时'}`);
  }
  return parts.join(' · ') || '定时已关闭';
});
const scheduleError = ref('');
const connected = ref(false);
const connecting = ref(false);
const connectionError = ref('');
const error = ref('');
const loadingError = ref('');
const retryingArticles = ref(false);
const submitting = ref(0);
const paused = ref('');
const waitingText = '等待浏览器使用权';
const browserWaiting = ref(false);
const postsBrowserWaiting = ref(false);
const pending = ref<BatchAction>();
const round = ref<Extract<BatchEvent, { type: 'start' }>>();
const roundStarted = ref(0);
const current = ref<Extract<BatchEvent, { type: 'working' }>>();
const logs = ref<LiveAttempt[]>([]);
const review = ref<BatchRecord['review']>(null);

const authorRun = ref<{
  requestId: number;
  handle: string;
  name: string;
  browser: string;
  started: number;
  progress?: AuthorProgress;
  stopping: boolean;
  waiting: boolean;
}>();
const linkRun = ref<{ url: string; started: number; waiting: boolean }>();
const postCompletion = ref<PostTask['status']>();
const completedRun = ref<CompletedRun>();

const done = computed(
  () => logs.value.filter(l => ['complete', 'failed', 'skipped'].includes(l.outcome)).length,
);
const added = computed(() => logs.value.reduce((sum, l) => sum + (l.report?.added ?? 0), 0));
const batchPercent = computed(() => {
  const total = round.value?.handles.length ?? 0;
  return total ? Math.min(100, Math.round((done.value / total) * 100)) : 0;
});
const authorPercent = computed(() => {
  const p = authorRun.value?.progress;
  if (!p || p.phase !== 'collect' || !p.found) return null;
  return Math.min(100, Math.round((p.done / p.found) * 100));
});
const articleActionsDisabled = computed(
  () =>
    !connected.value ||
    retryingArticles.value ||
    !!round.value ||
    !!authorRun.value ||
    !!mediaTask.value ||
    props.singleRepair,
);
const badge = computed(() => {
  if (
    browserWaiting.value ||
    postsBrowserWaiting.value ||
    authorRun.value?.waiting ||
    linkRun.value?.waiting
  )
    return waitingText;
  if (mediaTask.value) return '补采媒体中';
  if (round.value) return paused.value ? '已暂停' : '采集中';
  if (authorRun.value || linkRun.value) return '采集中';
  if (livePost.value) return '短文采集中';
  if (youtubeBusy.value)
    return youtubeFocusDetails.value?.task.id === youtubeRunning.value?.id &&
      youtubeFocusDetails.value?.run?.phase === 'paused'
      ? '已暂停'
      : '视频采集中';
  if (bilibiliBadge.value) return bilibiliBadge.value;
  if (scheduleError.value || postScheduleError.value || youtubeScheduleError.value)
    return '定时异常';
  const n = history.value.pending.length;
  if (n) return `${n} 待处理`;
  if (youtubePending.value) return '视频待处理';
  return latest.value?.state === 'interrupted' || youtubeRecords.value[0]?.status === 'interrupted'
    ? '已中断'
    : '';
});
watch(badge, value => emit('badge', value));

watch(
  () => props.active,
  active => {
    if (active) void refresh();
    else {
      completedRun.value = postCompletion.value = undefined;
      youtubeCompletedId.value = undefined;
    }
  },
);
watch(tab, nextTab => {
  if (nextTab === 'history') {
    if (platform.value === 'x') void refreshPosts();
    else if (platform.value === 'youtube') void refreshYoutube();
    else void bilibiliPanel.value?.refresh();
  }
  if (nextTab !== 'current') {
    completedRun.value = postCompletion.value = undefined;
    youtubeCompletedId.value = undefined;
  }
});

let generation = 0;
async function refresh() {
  void bilibiliPanel.value?.refresh();
  void refreshPosts();
  void refreshYoutube();
  const version = ++generation;
  now.value = Date.now();
  loadingError.value = '';
  try {
    const [result, accounts, config, browserConfig, follows] = await Promise.allSettled([
      batchHistory(),
      collectionAccounts(),
      collectionSettings(),
      browserSettings(),
      listFollows(),
    ]);
    if (version !== generation) return;
    const channels =
      follows.status === 'fulfilled'
        ? follows.value.filter(a => a.platform === 'youtube')
        : undefined;
    const biliFollows =
      follows.status === 'fulfilled'
        ? follows.value.filter(a => a.platform === 'bilibili')
        : undefined;
    bilibiliChannels.value = biliFollows && {
      enabled: biliFollows.filter(a => a.enabled).length,
      total: biliFollows.length,
    };
    youtubeHandles.value = new Map(channels?.map(channel => [channel.id, channel.handle]));
    youtubeChannels.value = channels && {
      enabled: channels.filter(a => a.enabled).length,
      total: channels.length,
    };
    youtubeConfigError.value =
      config.status === 'rejected'
        ? '无法读取定时配置：' + config.reason
        : follows.status === 'rejected'
          ? '无法读取频道名单：' + follows.reason
          : '';
    if (accounts.status === 'fulfilled') roster.value = accounts.value;
    if (config.status === 'fulfilled') plan.value = config.value.plan;
    else plan.value = undefined;
    browser.value =
      browserConfig.status === 'fulfilled' ? browserName(browserConfig.value.active) : '';
    if (result.status === 'rejected') throw result.reason;
    if (accounts.status === 'rejected') loadingError.value = String(accounts.reason);
    if (config.status === 'rejected') loadingError.value = '无法读取定时配置：' + config.reason;
    else if (browserConfig.status === 'rejected') loadingError.value = String(browserConfig.reason);
    history.value = result.value;
  } catch (e) {
    if (version === generation) loadingError.value = `读取任务失败：${e}`;
  }
}

function selectPlatform(source: Platform) {
  if (source === platform.value) return;
  platform.value = source;
  if (source === 'youtube') void refreshYoutube();
  else if (source === 'bilibili') void bilibiliPanel.value?.refresh();
  else {
    youtubeCompletedId.value = undefined;
    if (tab.value === 'history') void refreshPosts();
  }
}

function openYoutubeSettings() {
  selectPlatform('youtube');
  tab.value = 'settings';
  void refresh();
}

function openBilibiliSettings() {
  selectPlatform('bilibili');
  tab.value = 'settings';
  void refresh();
}

function openCollect(options?: CollectOptions) {
  const source = options?.platform ?? (options && 'handle' in options ? 'x' : platform.value);
  selectPlatform(source);
  tab.value = 'current';
  if (!connected.value) {
    const message = '无法接收采集进度，未发起任务。';
    if (source === 'bilibili') bilibiliPanel.value?.changed(message);
    else if (source === 'youtube') youtubeError.value = message;
    else error.value = message;
    return;
  }
  if (source === 'bilibili') {
    modal.value?.open({
      platform: 'bilibili',
      mode: options?.mode,
      accountId: options?.platform === 'bilibili' ? options.accountId : undefined,
    });
  } else if (source === 'youtube') {
    modal.value?.open({
      platform: 'youtube',
      mode: options?.mode,
      accountId: options?.platform === 'youtube' ? options.accountId : undefined,
    });
  } else {
    modal.value?.open({
      platform: 'x',
      mode: options?.mode,
      handle:
        options?.platform === 'youtube' || options?.platform === 'bilibili'
          ? undefined
          : options?.handle,
    });
  }
}
defineExpose({ refresh, openCollect, selectPlatform, openYoutubeSettings, openBilibiliSettings });

function update(event: BatchEvent) {
  switch (event.type) {
    case 'bilibilichanged':
      bilibiliPanel.value?.changed(event.error);
      break;
    case 'youtubechanged':
      youtubeScheduleError.value = event.error ?? '';
      youtubeDirty ||= !event.error;
      void refreshYoutube();
      break;
    case 'browserwaiting':
      browserWaiting.value = event.waiting;
      if (!round.value) emit('archiveBrowserWaiting', event.waiting);
      paused.value = '';
      if (pending.value === 'continue') pending.value = undefined;
      break;
    case 'postsbrowserwaiting':
      postsBrowserWaiting.value = event.waiting;
      break;
    case 'postschanged':
      postScheduleError.value = event.error ?? '';
      postsChanged = true;
      void refreshPosts();
      break;
    case 'scheduleerror':
      scheduleError.value = event.message;
      break;
    case 'progresserror':
      error.value = event.message;
      void refresh();
      break;
    case 'aborted':
    case 'finished': {
      const activeRound = round.value;
      if (event.type === 'aborted') error.value = event.message;
      if (review.value?.success) emit('updated');
      if (activeRound?.handles.length) {
        const snapshot = [...logs.value];
        const successCount = snapshot.filter(l => l.outcome === 'complete').length;
        const failedCount = snapshot.filter(l => l.outcome === 'failed').length;
        const addedCount = snapshot.reduce((sum, l) => sum + (l.report?.added ?? 0), 0);
        completedRun.value = {
          kind: 'batch',
          trigger: activeRound.trigger,
          specified: activeRound.specified,
          browser: browserName(activeRound.browser),
          total: activeRound.handles.length,
          success: successCount,
          failed: failedCount,
          added: addedCount,
          started: roundStarted.value || activeRound.to,
          ended: Date.now(),
          aborted: event.type === 'aborted' || event.summary.stopped,
          percent: batchPercent.value,
          logs: snapshot,
          review: review.value,
        };
      }
      review.value = null;
      round.value = current.value = pending.value = undefined;
      browserWaiting.value = false;
      paused.value = '';
      void refresh();
      break;
    }
    case 'start':
      browserWaiting.value = false;
      paused.value = scheduleError.value = '';
      completedRun.value = undefined;
      round.value = event;
      roundStarted.value = Date.now();
      logs.value = [];
      break;
    case 'review':
      review.value = event.progress;
      paused.value = '';
      if (pending.value === 'continue') pending.value = undefined;
      break;
    case 'working':
      current.value = event;
      paused.value = '';
      if (pending.value === 'continue') pending.value = undefined;
      break;
    case 'attempt':
      logs.value.unshift(event);
      current.value = undefined;
      if (event.report?.added) emit('updated');
      break;
    case 'paused':
      browserWaiting.value = false;
      paused.value = event.reason;
      pending.value = undefined;
  }
}

async function connect() {
  if (connected.value || connecting.value) return;
  connecting.value = true;
  connectionError.value = '';
  try {
    await watchBatch(update);
    connected.value = true;
    // Cover tasks that started before the single shared channel was subscribed.
    void refreshPosts();
    void refreshYoutube();
  } catch (e) {
    connectionError.value = `无法接收采集进度：${e}`;
  } finally {
    connecting.value = false;
  }
}

let timer: ReturnType<typeof setInterval>;
onMounted(() => {
  timer = setInterval(() => {
    now.value = Date.now();
  }, 15000);
  void refresh();
  void connect();
});
onUnmounted(() => clearInterval(timer));

const drawer = ref<HTMLDialogElement>();
function inspectYoutube(task: YoutubeTask) {
  youtubeSelectedId.value = task.id;
  drawer.value?.showModal();
}
function retryYoutube(task: YoutubeTask) {
  void runYoutube({ mode: 'youtubeRetry', taskId: task.id });
}
function openYoutubeVideo(id: string) {
  drawer.value?.close();
  const result = youtubeResult.value;
  const notice =
    result?.status === 'success' && result.videoId === id
      ? result.existing
        ? '视频已归档，未重复转写'
        : '视频逐字稿已入库'
      : undefined;
  emit('youtubeCollected', id, notice);
}

function article(id: string) {
  drawer.value?.close();
  emit('article', id);
}
const operation = ref<Operation>();
function inspectOperation(op: Operation) {
  operation.value = op;
  drawer.value?.showModal();
}
const selected = ref<BatchRecord>();
const details = ref<Attempt[]>([]);
const paywalled = computed(() => paywallTotal(details.value));
const unreported = computed(() => {
  const record = selected.value;
  return record?.handles.filter(h => !Object.hasOwn(record.outcomes, h)) ?? [];
});
watch(records, rows => {
  if (selected.value) selected.value = rows.find(r => r.id === selected.value?.id);
});
const detailError = ref('');
const selectedPost = computed(() => posts.value.find(task => task.id === postId.value));
const postPreview = ref<InstanceType<typeof FailureScreenshot>>();
const postAuthors = ref<PostAuthorRecord[]>([]);
function postAuthorStatus(item: PostAuthorRecord, task: PostTask) {
  if (item.status === 'success' && item.from === null) return '无需采集';
  if (item.status === 'success') return item.error ? '正文采集成功' : '成功';
  if (item.status === 'failed') return '失败';
  if (item.status) return batchStatusName[item.status];
  if (item.handle === task.current) return '采集中';
  return task.status === 'running' ? '待执行' : '未执行';
}
function inspectPost(task: PostTask) {
  postId.value = task.id;
  drawer.value?.showModal();
}
watch(selectedPost, async (task, previous, cleanup) => {
  if (!task) return;
  if (previous?.id !== task.id) postAuthors.value = [];
  let stale = false;
  cleanup(() => {
    stale = true;
  });
  detailError.value = '';
  try {
    const rows = await shortPostDetails(task.id);
    if (!stale) postAuthors.value = rows;
  } catch (e) {
    if (!stale) detailError.value = String(e);
  }
});

function inspect(record: BatchRecord) {
  selected.value = record;
  details.value = [];
  drawer.value?.showModal();
}
watch(selected, async (record, _, cleanup) => {
  if (!record) return;
  let stale = false;
  cleanup(() => {
    stale = true;
  });
  detailError.value = '';
  try {
    const result = await batchDetails(record.id);
    if (!stale) details.value = result;
  } catch (e) {
    if (!stale) detailError.value = String(e);
  }
});

async function repair(record: BatchRecord) {
  if (articleActionsDisabled.value || !record.media.remaining) return;
  drawer.value?.close();
  mediaTask.value = { id: record.id };
  const task = mediaTask.value;
  emit('repairing', true);
  error.value = mediaMessage.value = '';
  try {
    const result = await repairBatchMedia(record.id, event => {
      task.event = event;
    });
    if (result.saved) emit('updated');
    mediaMessage.value =
      `任务 #${record.id} · 计划补采 ${result.planned} 条媒体，实际采集 ${result.saved} 条` +
      (result.issues.length ? `。${result.issues.join('；')}` : '');
  } catch (e) {
    error.value = `补采未完成：${e}`;
  } finally {
    await refresh();
    mediaTask.value = undefined;
    emit('repairing', false);
  }
}

async function retryArticles(source?: number) {
  if (articleActionsDisabled.value) return;
  drawer.value?.close();
  tab.value = 'current';
  completedRun.value = postCompletion.value = undefined;
  retryingArticles.value = true;
  error.value = '';
  try {
    await collectBatch(true, source);
  } catch (e) {
    error.value = String(e);
    void refresh();
  } finally {
    retryingArticles.value = false;
  }
}

type LinkResult = Extract<Awaited<ReturnType<typeof collectContent>>, { mode: 'link' }>;
function showCollectedLink(result: LinkResult) {
  const label = result.content === 'Articles' ? '长文' : '短文';
  let text = result.existing ? `素材库已有该${label}，已定位` : `${label}已入库`;
  if (result.warnings.length) {
    text += ` · ${result.warnings[0]}${result.warnings.length > 1 ? ` 等 ${result.warnings.length} 项` : ''}`;
  }
  emit('collected', result.id, result.content, text);
}

let collectSequence = 0;
async function handleCollectSubmit({ request, name }: CollectSelection) {
  if (
    request.mode === 'bilibiliChannels' ||
    request.mode === 'bilibiliRetry' ||
    request.mode === 'bilibiliPart' ||
    (request.mode === 'link' &&
      (isBilibiliLink(request.url) ||
        (!linkDisplayPlatform(request.url) && platform.value === 'bilibili')))
  ) {
    selectPlatform('bilibili');
    tab.value = 'current';
    await bilibiliPanel.value?.run(request);
    return;
  }
  if (
    request.mode === 'youtubeChannels' ||
    request.mode === 'youtubeRetry' ||
    (request.mode === 'link' && (linkDisplayPlatform(request.url) ?? platform.value) === 'youtube')
  ) {
    await runYoutube(request);
    return;
  }
  selectPlatform('x');
  if (!connected.value) {
    error.value = '无法接收采集进度，未发起任务。';
    return;
  }
  if (request.mode === 'link' && linkRun.value) {
    error.value = '已有单篇链接采集正在进行，请等当前链接处理完成。';
    return;
  }
  tab.value = 'current';
  completedRun.value = postCompletion.value = undefined;
  error.value = '';
  submitting.value++;
  const requestId = ++collectSequence;
  const startedAt = Date.now();
  const handle =
    request.mode === 'authors' &&
    typeof request.author === 'string' &&
    request.content.includes('Articles')
      ? request.author
      : undefined;
  const singleAuthor = handle
    ? {
        requestId,
        handle,
        name: name ?? handle,
        browser: browser.value,
        started: startedAt,
        stopping: false,
        waiting: false,
      }
    : undefined;
  let authorEnded: number | undefined;
  if (singleAuthor && !articleActionsDisabled.value) authorRun.value = singleAuthor;
  if (request.mode === 'link')
    linkRun.value = { url: request.url, started: startedAt, waiting: false };
  try {
    // The Service arbitrates each kind separately, including a task that started
    // after the dialog opened. Submit the whole selection so one kind cannot hide the other.
    const result = await collectContent(request, event => {
      if (event.type === 'authorFinished') {
        authorEnded = event.ended;
        if (authorRun.value?.requestId === requestId) authorRun.value = undefined;
      } else if (singleAuthor && authorEnded === undefined) {
        if (authorRun.value?.requestId !== requestId) authorRun.value = singleAuthor;
        if (event.type === 'browserWaiting') authorRun.value.waiting = event.waiting;
        else authorRun.value.progress = event.progress;
      } else if (event.type === 'browserWaiting' && request.mode === 'link' && linkRun.value) {
        linkRun.value.waiting = event.waiting;
      }
    });
    if (result.mode === 'link') {
      showCollectedLink(result);
      return;
    }
    if (result.mode === 'youtube') {
      youtubeResult.value = result;
      youtubeCompletedId.value = result.taskId;
      youtubeDirty = true;
      return;
    }
    if (result.mode === 'bilibili') {
      emit('bilibiliChanged');
      return;
    }
    const errors: string[] = [];
    if (result.articles?.type === 'author' && singleAuthor) {
      const report = result.articles.report;
      if (report.added) emit('updated');
      completedRun.value = {
        kind: 'author',
        ...singleAuthor,
        ended: authorEnded ?? result.articles.ended,
        report,
      };
    } else if (result.articles?.type === 'failed') errors.push(`长文：${result.articles.message}`);
    if (result.posts?.type === 'task') postCompletion.value = result.posts.status;
    else if (result.posts?.type === 'failed') errors.push(`短文：${result.posts.message}`);
    if (errors.length) error.value = errors.join('；');
  } catch (e) {
    error.value = String(e);
  } finally {
    submitting.value--;
    if (authorRun.value?.requestId === requestId) authorRun.value = undefined;
    if (request.mode === 'link') linkRun.value = undefined;
    void refresh();
  }
}

async function stopSingleAuthor() {
  if (!authorRun.value || authorRun.value.stopping) return;
  authorRun.value.stopping = true;
  try {
    await stopAuthor();
  } catch (e) {
    error.value = String(e);
    if (authorRun.value) authorRun.value.stopping = false;
  }
}

function batchScope({ trigger, specified }: Pick<BatchRecord, 'trigger' | 'specified'>) {
  if (trigger === 'retry') return '待处理作者';
  return specified ? '指定作者' : '全名单采集';
}

async function control(action: BatchAction) {
  pending.value = action;
  error.value = '';
  try {
    await controlBatch(action);
  } catch (e) {
    pending.value = undefined;
    error.value = String(e);
  }
}
</script>

<template>
  <main :class="{ 'prototype-tasks': prototypeTasks, 'bilibili-tasks': platform === 'bilibili' }">
    <header class="task-head">
      <strong>采集任务</strong><span class="muted" aria-hidden="true">/</span>
      <div class="sources" role="group" aria-label="切换采集平台">
        <button
          v-for="(label, source) in platforms"
          :key="source"
          type="button"
          class="tab"
          :class="{ on: platform === source }"
          :aria-pressed="platform === source"
          @click="selectPlatform(source)"
        >
          <svg
            v-if="source === 'youtube'"
            viewBox="0 0 28 20"
            width="22"
            height="16"
            aria-hidden="true"
          >
            <rect width="28" height="20" rx="6" fill="#f03" />
            <path fill="white" d="M11 5.5v9l8-4.5z" /></svg
          ><BilibiliIcon v-else-if="source === 'bilibili'" />{{ label }}
        </button>
      </div>
    </header>
    <div class="task-tabs" role="group" aria-label="采集任务视图">
      <button
        type="button"
        class="tab"
        :class="{ on: tab === 'current' }"
        :aria-pressed="tab === 'current'"
        @click="tab = 'current'"
      >
        当前任务
      </button>
      <button
        type="button"
        class="tab"
        :class="{ on: tab === 'history' }"
        :aria-pressed="tab === 'history'"
        @click="tab = 'history'"
      >
        历史记录
      </button>
      <button
        type="button"
        class="configure"
        :aria-pressed="tab === 'settings'"
        @click="tab = 'settings'"
      >
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <path d="M3 7h4m6 0h8M3 17h8m6 0h4" />
          <circle cx="10" cy="7" r="3" />
          <circle cx="14" cy="17" r="3" /></svg
        >采集配置
      </button>
    </div>
    <div
      v-if="connectionError"
      :class="prototypeTasks ? 'retry-banner' : 'alerts warn'"
      role="alert"
    >
      {{ connectionError }} <button @click="connect">重新连接</button>
    </div>
    <div
      v-if="
        platform === 'x' &&
        (error || loadingError || scheduleError || paused || postScheduleError || postReadError)
      "
      :class="prototypeTasks ? 'retry-banner' : 'alerts warn'"
      role="alert"
    >
      <div v-if="error">{{ error }}</div>
      <div v-if="loadingError">{{ loadingError }}</div>
      <div v-if="scheduleError">定时采集异常：{{ scheduleError }}</div>
      <div v-if="postScheduleError">短文定时采集异常：{{ postScheduleError }}</div>
      <div v-if="postReadError">{{ postReadError }}</div>
      <div v-if="paused">{{ paused }}</div>
    </div>
    <div
      v-if="
        platform === 'youtube' &&
        (youtubeError ||
          youtubeReadError ||
          youtubeScheduleError ||
          youtubeConfigError ||
          youtubeProgressError)
      "
      class="retry-banner"
      role="alert"
    >
      <div v-if="youtubeError">{{ youtubeError }}</div>
      <div v-if="youtubeReadError">
        {{ youtubeReadError }} <button @click="refreshYoutube">重试读取</button>
      </div>
      <div v-if="youtubeConfigError">{{ youtubeConfigError }}</div>
      <div v-if="youtubeProgressError">{{ youtubeProgressError }}</div>
      <div v-if="youtubeScheduleError">YouTube 定时采集异常：{{ youtubeScheduleError }}</div>
    </div>
    <RepairStatus
      v-if="mediaTask"
      :waiting="browserWaiting"
      v-show="platform === 'x'"
      :progress="mediaTask.event?.progress"
      :title="
        mediaTask.event
          ? `第 ${mediaTask.event.index} / ${mediaTask.event.articles} 篇 · 已保存 ${mediaTask.event.saved} / ${mediaTask.event.planned} 项 · ${mediaTask.event.title}`
          : `任务 #${mediaTask.id}`
      "
    />
    <div v-else-if="platform === 'x' && mediaMessage" class="media-result" role="status">
      <span>{{ mediaMessage }}</span><button @click="mediaMessage = ''">关闭</button>
    </div>
    <HistoryList
      v-show="tab === 'history' && platform === 'x'"
      :records="records"
      :posts="postHistory"
      @post="inspectPost"
      :operations="history.operations"
      :disabled="articleActionsDisabled"
      :repairing="mediaTask?.id"
      @details="inspect"
      @repair="repair"
      @operation="inspectOperation"
      @refresh="refresh"
    />
    <HistoryList
      :visible="tab === 'history' && platform === 'youtube'"
      :youtube="youtubeRecords"
      @youtube="inspectYoutube"
      @refresh="refreshYoutube"
    />
    <BrowserSettings
      v-show="tab === 'settings'"
      :active="props.active && tab === 'settings'"
      :platform="platform"
      :channels="youtubeChannels"
      :bilibili-channels="bilibiliChannels"
      @saved="refresh"
    />
    <div v-show="platform === 'bilibili' && tab !== 'settings'" class="bilibili-pane">
      <BilibiliTaskPanel
        ref="bilibiliPanel"
        :tab="tab"
        :active="active && platform === 'bilibili' && tab !== 'settings'"
        :connected="connected"
        @collect="openCollect()"
        @history="tab = 'history'"
        @changed="emit('bilibiliChanged')"
        @collected="(id, notice) => emit('bilibiliCollected', id, notice)"
        @badge="bilibiliBadge = $event"
        @configure="openBilibiliSettings"
      />
    </div>
    <section v-if="tab === 'current' && platform === 'youtube'" class="current">
      <YoutubeTaskRun
        v-if="youtubeBusy"
        :task="youtubeRunning"
        :details="youtubeRunning ? youtubeCurrentDetails : undefined"
        :submitted="youtubeSubmission"
        :action="youtubeControlPending"
        :connected="connected"
        @collect="openCollect()"
        @control="controlYoutubeRun"
      />
      <div
        v-else-if="youtubeCompleted"
        class="status-card"
        :class="{ done: youtubeCompleted.status === 'success' }"
        role="status"
      >
        <div class="status-top">
          <span class="pill" :class="youtubeCompleted.status === 'success' ? 'done' : 'paused'">
            {{
              youtubeCompleted.status === 'success'
                ? '✓ 本轮已完成'
                : youtubeCompleted.stopped
                  ? '本轮已终止'
                  : youtubeTaskStatusLabel(youtubeCompleted)
            }}
          </span>
          <strong
            >{{ triggerName[youtubeCompleted.trigger] }} ·
            {{ youtubeRunTitle(youtubeCompleted, youtubeAttempts) }}</strong
          >
          <span class="status-meta">已归入历史记录</span>
          <div class="status-actions row">
            <button v-if="youtubeCompletedVideo" @click="openYoutubeVideo(youtubeCompletedVideo)">
              查看素材
            </button>
            <button class="primary" :disabled="!connected" @click="openCollect()">
              ＋ 发起采集
            </button>
            <button @click="tab = 'history'">在历史记录查看</button>
            <button @click="youtubeCompletedId = undefined">返回空闲</button>
          </div>
        </div>
        <p style="margin-top: 10px">
          <template v-if="youtubeCompletedVideo">{{
            youtubeResult?.existing ? '已归档，未重复转写。' : '已归档 1 条逐字稿。'
          }}</template>
          <template
            v-else-if="
              youtubeCompleted.kind === 'channels' && youtubeCompleted.status === 'success'
            "
            >{{
              youtubeCompleted.added
                ? `已归档 ${youtubeCompleted.added} 条逐字稿。`
                : '检查完成，没有新视频。'
            }}</template
          >
          <template v-else-if="youtubeCompleted.kind === 'metrics' && youtubeAttempts.length"
            >互动更新 · 成功
            {{ youtubeAttempts.filter(item => item.result.status === 'success').length }} · 失败
            {{ youtubeAttempts.filter(item => item.result.status === 'failed').length }}</template
          >
          <template v-else>{{ youtubeTaskResult(youtubeCompleted) }}</template>
          <span v-if="youtubeCompleted.error && !youtubeCompleted.stopped" class="warn">
            · {{ youtubeCompleted.error }}</span
          >
        </p>
      </div>
      <template v-else>
        <div v-if="youtubePending" class="retry-banner">
          <span v-if="youtubePending.kind === 'channels'">
            上次有 <strong>{{ youtubePending.unresolved }} 个</strong> 频道未采集成功<template
              v-if="youtubePendingNames.length"
              >（{{ youtubePendingNames.join('、') }}）</template
            >
          </span>
          <span v-else
            >上次有 <strong>{{ youtubePending.unresolved }} 个</strong> 视频未采集成功</span
          >
          <button :disabled="!connected" @click="retryYoutube(youtubePending)">
            重试失败任务（{{ youtubePending.unresolved }}）
          </button>
        </div>
        <div class="idle">
          <div class="idle-icon" aria-hidden="true">
            <svg viewBox="0 0 24 24">
              <circle cx="12" cy="12" r="9" />
              <path d="M12 7v5l3 2" />
            </svg>
          </div>
          <h2>当前没有正在运行的采集任务</h2>
          <p>已完成的任务和逐频道明细，统一在「历史记录」中查看。</p>
          <div class="idle-actions">
            <button class="primary" :disabled="!connected" @click="openCollect()">
              ＋ 发起采集
            </button>
            <button @click="tab = 'history'">查看历史记录</button>
          </div>
          <div class="idle-foot">
            <template v-if="youtubeChannels"
              >已启用 {{ youtubeChannels.enabled }} 个频道 · </template
            >{{ youtubeScheduleSummary(plan?.youtube) }}
          </div>
        </div>
      </template>
    </section>
    <section v-if="tab === 'current' && platform === 'x'" class="current">
      <div v-if="postsBrowserWaiting" class="status-card" role="status">
        <div class="status-top">
          <span class="pill paused"><i class="dot" aria-hidden="true" />{{ waitingText }}</span>
          <strong>采集短文</strong>
        </div>
      </div>
      <div v-else-if="livePost" class="status-card" role="status">
        <div class="status-top">
          <span class="pill running"><i class="dot" aria-hidden="true" />采集中</span>
          <strong
            >{{ triggerName[livePost.trigger] }} ·
            {{ livePost.postId ? '单篇短文' : '采集短文' }}</strong
          >
          <span class="status-meta">{{ date(livePost.started) }}</span>
          <div class="status-actions"><button @click="inspectPost(livePost)">查看详情</button></div>
        </div>
        <div class="progress-wrap">
          <div class="progress-track">
            <div
              class="progress-fill"
              :style="{
                width: (livePost.total ? (livePost.completed / livePost.total) * 100 : 0) + '%',
              }"
            />
          </div>
          <div class="progress-info">
            <span>{{ livePost.current ? '正在采集 @' + livePost.current : '正在更新进度…' }}</span>
            <span
              >已处理 <strong>{{ livePost.completed }} / {{ livePost.total }}</strong> 位 · 失败
              {{ livePost.failed }} 位 · 本轮入库 <strong>{{ livePost.added }}</strong> 条</span
            >
          </div>
        </div>
      </div>
      <div
        v-else-if="postCompletion"
        class="status-card"
        :class="{ done: postCompletion === 'success' }"
        role="status"
      >
        <div class="status-top">
          <span class="pill" :class="postCompletion === 'success' ? 'done' : 'paused'">{{
            batchStatusName[postCompletion]
          }}</span>
          <strong>手动 · 采集短文</strong>
          <span class="status-meta">已归入历史记录</span>
          <div class="status-actions"><button @click="tab = 'history'">在历史记录查看</button></div>
        </div>
      </div>
      <div v-if="browserWaiting && !round && !mediaTask" class="status-card" role="status">
        <div class="status-top">
          <span class="pill paused"><i class="dot" aria-hidden="true" />{{ waitingText }}</span>
          <strong>采集长文</strong>
        </div>
      </div>
      <!-- 运行态：批量采集 -->
      <template v-if="round">
        <div class="status-card" role="status">
          <div class="status-top">
            <span class="pill" :class="paused || browserWaiting ? 'paused' : 'running'"
              ><i class="dot" aria-hidden="true" />{{
                paused ? '已暂停' : browserWaiting ? waitingText : '采集中'
              }}</span
            >
            <strong
              >{{ triggerName[round.trigger] }} · {{ batchScope(round) }}（{{
                round.handles.length
              }}
              位作者）</strong
            >
            <span class="status-meta"
              >{{ browserName(round.browser) }} · {{ date(roundStarted || round.to) }}</span
            >
            <div class="status-actions">
              <button class="primary" :disabled="!connected" @click="openCollect()">
                ＋ 发起采集
              </button>
              <button :disabled="!!pending" @click="control(paused ? 'continue' : 'pause')">
                {{ paused ? '继续采集' : '暂停采集' }}
              </button>
              <button class="danger-ghost" :disabled="pending === 'stop'" @click="control('stop')">
                终止采集
              </button>
            </div>
          </div>
          <div class="progress-wrap">
            <div class="progress-track">
              <div class="progress-fill" :style="{ width: batchPercent + '%' }" />
            </div>
            <div class="progress-info">
              <span v-if="pending === 'stop' || pending === 'pause'">
                正在{{ pending === 'stop' ? '终止' : '暂停' }}，已开始的单篇会先处理完。
              </span>
              <span v-else-if="paused">已暂停，点击「继续采集」将从当前位置继续。</span>
              <span v-else-if="browserWaiting">{{ waitingText }}</span>
              <span v-else-if="current">
                {{ current.retry ? '自动重试' : '正在采集' }}
                <strong>@{{ current.handle }}</strong> ·
                <template v-if="current.progress?.phase === 'collect'">
                  已处理 {{ current.progress.done }} / {{ current.progress.found }} 篇
                </template>
                <template v-else>检查专栏，已发现 {{ current.progress?.found ?? 0 }} 篇</template>
              </span>
              <span v-else>正在准备下一位作者…</span>
              <span>
                已处理 <strong>{{ done }} / {{ round.handles.length }}</strong> 位 · 本轮入库
                <strong>{{ added }}</strong> 篇
              </span>
            </div>
          </div>
        </div>
        <MetricLog v-if="review" :review="review" live @article="article" />
        <BatchAttempts :logs="logs" />
      </template>

      <!-- 运行态：单作者采集 -->
      <template v-else-if="authorRun">
        <div class="status-card" role="status">
          <div class="status-top">
            <span class="pill" :class="authorRun.waiting ? 'paused' : 'running'">
              <i class="dot" aria-hidden="true" />{{ authorRun.waiting ? waitingText : '采集中' }}
            </span>
            <strong>手动 · 单作者采集（{{ authorRun.name }} @{{ authorRun.handle }}）</strong>
            <span class="status-meta">{{ authorRun.browser }} · {{ date(authorRun.started) }}</span>
            <div class="status-actions">
              <button class="primary" :disabled="!connected" @click="openCollect()">
                ＋ 发起采集
              </button>
              <button class="danger-ghost" :disabled="authorRun.stopping" @click="stopSingleAuthor">
                {{ authorRun.stopping ? '正在停止…' : '停止采集' }}
              </button>
            </div>
          </div>
          <div class="progress-wrap">
            <div class="progress-track">
              <div
                class="progress-fill"
                :class="{ indeterminate: authorPercent === null }"
                :style="authorPercent !== null ? { width: authorPercent + '%' } : undefined"
              />
            </div>
            <div class="progress-info">
              <span v-if="authorRun.stopping">正在停止，当前文章处理完后不再打开下一篇。</span>
              <span v-else-if="authorRun.waiting">{{ waitingText }}</span>
              <span v-else-if="authorRun.progress?.phase === 'collect'">
                正在抓取文章 · 已完成
                <strong>{{ authorRun.progress.done }} / {{ authorRun.progress.found }}</strong> 篇
              </span>
              <span v-else>
                正在检查作者专栏 · 已发现 <strong>{{ authorRun.progress?.found ?? 0 }}</strong> 篇
              </span>
              <span>请勿关闭浏览器或退出工作台</span>
            </div>
          </div>
        </div>
      </template>

      <!-- 运行态：单篇链接采集 -->
      <template v-else-if="linkRun">
        <div class="status-card" role="status">
          <div class="status-top">
            <span class="pill" :class="linkRun.waiting ? 'paused' : 'running'">
              <i class="dot" aria-hidden="true" />{{ linkRun.waiting ? waitingText : '采集中' }}
            </span>
            <strong>手动 · 单篇链接采集</strong>
            <span class="status-meta">{{ date(linkRun.started) }}</span>
          </div>
          <div class="progress-wrap">
            <div class="progress-track">
              <div class="progress-fill indeterminate" />
            </div>
            <div class="progress-info">
              <span>{{ linkRun.url }}</span>
              <span>识别原帖后采集，完成后自动定位阅读</span>
            </div>
          </div>
        </div>
      </template>

      <!-- 刚完成态：批量采集 -->
      <template v-else-if="completedRun?.kind === 'batch'">
        <div class="status-card" :class="{ done: !completedRun.aborted && !completedRun.failed }">
          <div class="status-top">
            <span
              class="pill"
              :class="completedRun.aborted || completedRun.failed ? 'paused' : 'done'"
            >
              {{
                completedRun.aborted
                  ? '本轮已终止'
                  : completedRun.failed
                    ? '部分失败'
                    : '✓ 本轮已完成'
              }}
            </span>
            <strong
              >{{ triggerName[completedRun.trigger] }} · {{ batchScope(completedRun) }}（{{
                completedRun.total
              }}
              位作者）</strong
            >
            <span class="status-meta"
              >{{ completedRun.browser }} · 耗时
              {{ duration({ started: completedRun.started, ended: completedRun.ended }) }} ·
              已归入历史记录</span
            >
            <div class="status-actions">
              <button class="primary" :disabled="!connected" @click="openCollect()">
                ＋ 发起采集
              </button>
              <button @click="tab = 'history'">在历史记录查看</button>
              <button @click="completedRun = undefined">返回空闲</button>
            </div>
          </div>
          <div class="progress-wrap">
            <div class="progress-track">
              <div
                class="progress-fill"
                :class="{ done: !completedRun.aborted && !completedRun.failed }"
                :style="{ width: completedRun.percent + '%' }"
              />
            </div>
            <div class="progress-info">
              <span>
                作者 <strong>{{ completedRun.total }}</strong> · 成功
                <strong>{{ completedRun.success }}</strong> · 失败
                <strong>{{ completedRun.failed }}</strong> · 入库
                <strong>{{ completedRun.added }}</strong> 篇
              </span>
              <span>切走再回来后恢复空闲态</span>
            </div>
          </div>
        </div>
        <MetricLog v-if="completedRun.review" :review="completedRun.review" @article="article" />
        <BatchAttempts :logs="completedRun.logs" />
      </template>

      <!-- 刚完成态：单作者采集 -->
      <template v-else-if="completedRun?.kind === 'author'">
        <div
          class="status-card"
          :class="{ done: !completedRun.report.incomplete && !completedRun.report.failed }"
        >
          <div class="status-top">
            <span
              class="pill"
              :class="
                completedRun.report.incomplete || completedRun.report.failed ? 'paused' : 'done'
              "
            >
              {{ completedRun.report.incomplete ? '同步未完成' : '✓ 本轮已完成' }}
            </span>
            <strong>手动 · 单作者采集（{{ completedRun.name }} @{{ completedRun.handle }}）</strong>
            <span class="status-meta"
              >{{ completedRun.browser }} · 耗时
              {{ duration({ started: completedRun.started, ended: completedRun.ended }) }} ·
              已归入历史记录</span
            >
            <div class="status-actions">
              <button
                v-if="completedRun.report.first"
                class="primary"
                @click="article(completedRun.report.first)"
              >
                查看文章
              </button>
              <button
                :class="{ primary: !completedRun.report.first }"
                :disabled="!connected"
                @click="openCollect()"
              >
                ＋ 发起采集
              </button>
              <button @click="tab = 'history'">在历史记录查看</button>
              <button @click="completedRun = undefined">返回空闲</button>
            </div>
          </div>
          <div class="author-report">
            <div>
              发现 <strong>{{ completedRun.report.found }}</strong> 篇 · 入库
              <strong>{{ completedRun.report.added }}</strong> 篇 · 已有
              <strong>{{ completedRun.report.existing }}</strong> 篇 · 付费跳过
              <strong>{{ completedRun.report.skipped }}</strong> 篇 · 失败
              <strong>{{ completedRun.report.failed }}</strong> 篇
            </div>
            <div>
              目标区间：{{ date(completedRun.report.from) }} — {{ date(completedRun.report.to) }}
              <template v-if="completedRun.report.oldest !== null">
                · 专栏最早读到：{{ date(completedRun.report.oldest) }}
              </template>
            </div>
            <div v-if="completedRun.report.partial" class="warn">
              {{ missingMedia(completedRun.report.partial, completedRun.report.missing_items) }}
            </div>
            <div v-if="completedRun.report.noArticleTab">作者暂无长文专栏</div>
            <div v-if="completedRun.report.incomplete" class="warn">
              {{ completedRun.report.incomplete }}。如需再次采集，请重新指定采集时长。
            </div>
          </div>
        </div>
      </template>

      <!-- 空闲态 -->
      <template v-else>
        <div v-if="history.pending.length" class="retry-banner">
          <span>
            上次有 <strong>{{ history.pending.length }} 位</strong> 作者未采集成功（{{
              history.pending.map(h => '@' + h).join('、')
            }}）
          </span>
          <button :disabled="articleActionsDisabled" @click="retryArticles()">
            重试失败任务（{{ history.pending.length }}）
          </button>
        </div>
        <div v-if="history.prior.length" class="prior">
          <b>旧版本未解决的同步错误</b> · 仅保留最后一次错误
          <div v-for="p in history.prior" :key="p.handle">
            {{ date(p.at) }}　@{{ p.handle }}　{{ p.message }}
          </div>
        </div>
        <div class="idle">
          <div class="idle-icon" aria-hidden="true">
            <svg viewBox="0 0 24 24">
              <circle cx="12" cy="12" r="9" />
              <path d="M12 7v5l3 2" />
            </svg>
          </div>
          <h2>
            {{
              livePost
                ? '短文正在采集，长文可独立运行'
                : submitting || retryingArticles
                  ? '正在处理采集请求…'
                  : '当前没有正在运行的采集任务'
            }}
          </h2>
          <p>已完成的任务和逐作者明细，统一在「历史记录」中查看。</p>
          <div class="idle-actions">
            <button class="primary" :disabled="!connected" @click="openCollect()">
              ＋ 发起采集
            </button>
            <button @click="tab = 'history'">查看历史记录</button>
          </div>
          <div class="idle-foot">
            {{ browser || '未配置浏览器' }} · 已启用 {{ roster.length }} 位作者 ·
            {{ scheduleSummary }}
          </div>
        </div>
      </template>
    </section>

    <Teleport to="body">
      <CollectModal
        ref="modal"
        :articles-busy="articleActionsDisabled"
        :posts-busy="!!livePost || postsBrowserWaiting"
        :youtube-busy="youtubeBusy"
        :bilibili-busy="bilibiliPanel?.busy"
        @submit="handleCollectSubmit"
      />
    </Teleport>

    <dialog
      ref="drawer"
      :class="youtubeSelectedId !== undefined ? 'drawer' : 'detail-drawer'"
      :aria-label="youtubeSelectedId === undefined ? '任务详情' : undefined"
      :aria-labelledby="youtubeSelectedId !== undefined ? 'modal-title' : undefined"
      @close="selected = operation = postId = youtubeSelectedId = undefined"
    >
      <YoutubeTaskDetailsView
        v-if="youtubeSelected"
        :task="youtubeSelected"
        :busy="youtubeBusy || !connected"
        @close="drawer?.close()"
        @retry="retryYoutube"
        @video="openYoutubeVideo"
      />
      <div v-else-if="selectedPost" class="drawer-content">
        <header>
          <strong>任务详情 · 采集短文 #{{ selectedPost.id }}</strong>
          <button autofocus @click="drawer?.close()">关闭</button>
        </header>
        <div class="summary">
          <b>{{ triggerName[selectedPost.trigger] }} · {{ batchStatusName[selectedPost.status] }}</b
          >{{ postResult(selectedPost) }}
          <div>
            开始 {{ date(selectedPost.started) }}　结束
            {{ selectedPost.ended ? date(selectedPost.ended) : '—' }}　耗时
            {{ duration(selectedPost) }}
          </div>
          <div v-if="selectedPost.postId">单篇链接 · 帖子 {{ selectedPost.postId }}</div>
          <div v-else>
            {{ selectedPost.trigger === 'scheduled' ? '计划区间' : '任务区间' }}：{{
              date(selectedPost.from)
            }}
            — {{ date(selectedPost.to) }}
          </div>
          <div v-if="selectedPost.failed && !selectedPost.postId">
            {{
              selectedPost.trigger === 'scheduled'
                ? '失败作者的采集进度已保留，下轮从原起点继续。'
                : '已入库的短文保留；可重新指定时长发起采集。'
            }}
          </div>
          <div v-if="selectedPost.error" class="warn">{{ selectedPost.error }}</div>
          <div v-if="detailError" class="warn">{{ detailError }}</div>
        </div>
        <FailureScreenshot ref="postPreview" />
        <div class="post-log">
          <table aria-label="短文采集日志">
            <thead>
              <tr>
                <th>作者</th>
                <th>{{ selectedPost.postId ? '发布时间' : '采集区间' }}</th>
                <th>入库</th>
                <th>执行结果</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="item in postAuthors" :key="item.handle">
                <td>@{{ item.handle }}</td>
                <td>
                  <template v-if="item.coveredThrough !== null"
                    >已覆盖至 {{ date(item.coveredThrough) }}</template
                  >
                  <template v-else-if="item.from === null">本轮无可采区间</template>
                  <template v-else
                    >{{ date(item.from)
                    }}<template v-if="!selectedPost.postId"
                      ><br />至 {{ date(item.to) }}</template
                    ></template
                  >
                </td>
                <td>{{ item.added }} 条</td>
                <td :class="{ warn: item.error }">
                  {{ postAuthorStatus(item, selectedPost) }}
                  <div v-if="item.error">{{ item.error }}</div>
                  <button
                    v-if="item.hasScreenshot"
                    @click="
                      postPreview?.show(
                        '@' + item.handle,
                        shortPostScreenshot(selectedPost.id, item.handle),
                      )
                    "
                  >
                    查看截图
                  </button>
                </td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
      <div v-else-if="operation" class="drawer-content">
        <header>
          <strong>任务详情 · {{ taskName[taskType(operation)] }}</strong
          ><button autofocus @click="drawer?.close()">关闭</button>
        </header>
        <div class="summary">
          <b>手动 · {{ operationResult(operation) }}</b
          >{{ date(operation.started) }}
          <div>
            执行对象：<button
              v-if="operation.article"
              class="article"
              @click="article(operation.article)"
            >
              {{ operation.target }}</button
            ><template v-else>{{ operation.target }}</template>
          </div>
          <div v-if="operation.message" class="warn">{{ operation.message }}</div>
        </div>
      </div>
      <div v-else-if="selected" class="drawer-content">
        <header>
          <strong>任务详情 · 采集长文 #{{ selected.id }}</strong>
          <button
            v-if="selected.media.remaining"
            :disabled="articleActionsDisabled"
            @click="repair(selected)"
          >
            补采媒体（{{ selected.media.remaining }} 项）
          </button>
          <button
            v-if="selected.unresolved.length"
            class="primary"
            :disabled="articleActionsDisabled"
            @click="retryArticles(selected.id)"
          >
            重试本轮待处理作者（{{ selected.unresolved.length }}）
          </button>
          <button autofocus @click="drawer?.close()">关闭</button>
        </header>
        <div class="summary">
          <b>{{ triggerName[selected.trigger] }} · 新文采集：{{ status(selected) }}</b
          >{{ browserName(selected.browser) }}
          <span v-if="selected.specified"> · 手动指定</span>
          <span v-if="selected.source"> · 重试自 #{{ selected.source }}</span>
          <div>
            开始 {{ date(selected.started) }}　结束
            {{ selected.ended ? date(selected.ended) : '—' }}　耗时 {{ duration(selected) }}
          </div>
          <div>
            作者 {{ selected.handles.length }} 位 · 成功 {{ counts(selected).success }} · 失败
            {{ counts(selected).failed }} · 跳过 {{ counts(selected).skipped }} 位 · 入库
            {{ selected.added }} 篇
            <span v-if="paywalled" title="按每位作者最近一次执行统计">
              · 付费订阅专属跳过 {{ paywalled }} 篇</span
            >
          </div>
          <div v-if="selected.unresolved.length" class="warn">
            待处理：{{ selected.unresolved.map(h => '@' + h).join('、') }}
          </div>
          <div v-else-if="counts(selected).failed">本轮失败已通过后续同步解决</div>
          <div v-if="selected.media.remaining" class="warn">
            {{ missingMedia(selected.media.articles, selected.media.remaining) }}
          </div>
          <div v-if="selected.media.planned">
            最近补采：计划 {{ selected.media.planned }} 项，实际补齐 {{ selected.media.saved }} 项
          </div>
          <div v-if="selected.media.unverified" class="warn">
            旧任务无法核实部分文章归属，相关缺失数保留原值，未自动补采。
          </div>
          <div v-if="unreported.length">无执行结果：{{ unreported.join('、') }}</div>
          <div v-if="detailError" class="warn">{{ detailError }}</div>
        </div>
        <MetricLog v-if="selected.review" :review="selected.review" @article="article" />
        <BatchAttempts :id="selected.id" :logs="details" />
      </div>
    </dialog>
  </main>
</template>

<style scoped>
main:not(.prototype-tasks) .task-head {
  min-height: 52px;
  padding: 0 16px;
  gap: 8px;
  flex-wrap: wrap;
  color: var(--text);
  font-size: 14px;
  font-weight: 600;
}
main:not(.prototype-tasks) .task-head strong {
  font-size: inherit;
  white-space: nowrap;
}
main:not(.prototype-tasks) .task-head .muted {
  color: var(--muted);
  font-size: 12px;
}
main:not(.prototype-tasks) .sources {
  display: flex;
  gap: 2px;
  background: #f1f4f8;
  border: 1px solid var(--line);
  border-radius: 6px;
  padding: 2px;
}
main:not(.prototype-tasks) .sources .tab {
  display: flex;
  align-items: center;
  justify-content: center;
  min-height: 24px;
  min-width: 44px;
  gap: 6px;
  padding: 2px 10px;
  border: 0;
  border-radius: 5px;
  background: none;
  color: #536479;
  font-size: 13px;
  font-weight: 500;
}
main:not(.prototype-tasks) .sources .tab:hover:not(.on) {
  background: #eef4fb;
}
main:not(.prototype-tasks) .sources .tab.on {
  background: white;
  color: var(--accent);
  font-weight: 600;
  box-shadow: 0 1px 4px #16325a22;
}
main:not(.prototype-tasks) .sources svg {
  width: 18px;
  height: 13px;
  stroke: none;
}
main:not(.prototype-tasks) .task-tabs {
  flex: none;
  display: flex;
  align-items: center;
  gap: 18px;
  padding: 0 var(--page-gutter);
  border-bottom: 1px solid var(--line);
}
main:not(.prototype-tasks) .task-tabs button {
  min-height: 30px;
  border: 0;
  padding: 12px 0;
  border-radius: 0;
  background: transparent;
  color: var(--muted);
  font-size: 13px;
  line-height: 1.6;
}
main:not(.prototype-tasks) .task-tabs button:focus-visible {
  outline-offset: -2px;
}
main:not(.prototype-tasks) .task-tabs button[aria-pressed='true'] {
  color: var(--accent);
  box-shadow: inset 0 -2px var(--accent);
  font-weight: 600;
}
main:not(.prototype-tasks) .task-tabs button.configure {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  margin-left: auto;
  padding: 5px 8px;
  border-radius: 5px;
  color: var(--accent);
  font-weight: 500;
}
main:not(.prototype-tasks) .task-tabs button.configure:hover {
  background: #f5f7fa;
}
main:not(.prototype-tasks) .configure svg {
  width: 17px;
  height: 17px;
  stroke: currentColor;
  fill: none;
  stroke-width: 1.8;
  stroke-linecap: round;
}
@media (max-width: 760px) {
  main:not(.prototype-tasks) .sources .tab {
    min-width: 42px;
    padding-inline: 9px;
  }
}
@media (max-width: 510px) {
  main:not(.prototype-tasks) .task-head {
    font-size: 13px;
  }
  main:not(.prototype-tasks) .task-tabs {
    gap: 11px;
    padding-inline: 10px;
  }
  main:not(.prototype-tasks) .task-tabs button.configure {
    padding-inline: 0;
  }
}
.article {
  padding: 0;
  color: var(--accent);
  border: none;
  white-space: normal;
  text-align: left;
}
main:not(.prototype-tasks) .current {
  min-height: 0;
  flex: 1;
  display: flex;
  flex-direction: column;
  overflow: auto;
}
main:not(.prototype-tasks) .retry-banner {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 9px var(--page-gutter);
  background: #fff8ec;
  border-bottom: 1px solid #f0dfc2;
  color: #94601e;
  font-size: 12px;
}
main:not(.prototype-tasks) .retry-banner button {
  height: 30px;
  flex-shrink: 0;
}
main:not(.prototype-tasks) .idle {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  text-align: center;
  padding: 48px var(--page-gutter);
}
main:not(.prototype-tasks) .idle-icon {
  width: 44px;
  height: 44px;
  border-radius: 12px;
  background: #f1f5fa;
  color: #5b789b;
  display: grid;
  place-items: center;
  margin-bottom: 14px;
}
main:not(.prototype-tasks) .idle-icon svg {
  width: 22px;
}
main:not(.prototype-tasks) .idle h2 {
  margin: 0;
  font-size: 15px;
  font-weight: 600;
  color: var(--text);
}
main:not(.prototype-tasks) .idle p {
  margin: 6px 0 18px;
  font-size: 12px;
  color: var(--muted);
}
main:not(.prototype-tasks) .idle-actions {
  display: flex;
  align-items: center;
  gap: 10px;
}
main:not(.prototype-tasks) .idle-actions button {
  height: 32px;
}
main:not(.prototype-tasks) .idle-foot {
  margin-top: 22px;
  font-size: 12px;
  color: var(--muted);
}
main:not(.prototype-tasks) .status-card {
  padding: 14px var(--page-gutter);
  border-bottom: 1px solid var(--line);
  background: #f8fafd;
  flex-shrink: 0;
}
main:not(.prototype-tasks) .status-card.done {
  background: #f5fbf7;
}
main:not(.prototype-tasks) .status-top {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}
main:not(.prototype-tasks) .status-top strong {
  font-size: 13px;
  color: var(--text);
}
main:not(.prototype-tasks) .status-meta {
  font-size: 12px;
  color: var(--muted);
}
main:not(.prototype-tasks) .status-actions {
  margin-left: auto;
  display: flex;
  align-items: center;
  gap: 8px;
}
main:not(.prototype-tasks) .status-actions button {
  height: 30px;
}
main:not(.prototype-tasks) .danger-ghost {
  color: #ad3526;
  border-color: #e4b7ae;
}
main:not(.prototype-tasks) .danger-ghost:hover {
  background: #fdf2f0;
}
main:not(.prototype-tasks) .pill {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 2px 9px;
  border-radius: 99px;
  font-size: 11px;
  font-weight: 600;
}
main:not(.prototype-tasks) .pill.running {
  background: #dfe9f6;
  color: var(--accent);
}
main:not(.prototype-tasks) .pill.paused {
  background: #fff0d7;
  color: #935709;
}
main:not(.prototype-tasks) .pill.done {
  background: #e7f6ee;
  color: #166a45;
}
main:not(.prototype-tasks) .dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: currentColor;
}
main:not(.prototype-tasks) .progress-wrap {
  margin-top: 10px;
}
main:not(.prototype-tasks) .progress-track {
  width: 100%;
  height: 6px;
  border-radius: 99px;
  background: #dce5f0;
  overflow: hidden;
}
main:not(.prototype-tasks) .progress-fill {
  height: 100%;
  border-radius: 99px;
  background: var(--accent);
  transition: width 0.25s ease;
}
main:not(.prototype-tasks) .progress-fill.done {
  background: #16744c;
}
main:not(.prototype-tasks) .progress-fill.indeterminate {
  width: 100%;
  background: linear-gradient(90deg, #d4e1ef 30%, #204f83 50%, #d4e1ef 70%) 0 0 / 200% 100%;
  animation: pulse-bar 1.5s linear infinite;
}
@keyframes pulse-bar {
  to {
    background-position: -200% 0;
  }
}
main:not(.prototype-tasks) .progress-info {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin-top: 7px;
  font-size: 12px;
  color: var(--muted);
  font-variant-numeric: tabular-nums;
}
main:not(.prototype-tasks) .progress-info strong {
  color: var(--text);
}
main:not(.prototype-tasks) .author-report {
  margin-top: 10px;
  font-size: 12px;
  line-height: 1.8;
  color: var(--muted);
  font-variant-numeric: tabular-nums;
}
main:not(.prototype-tasks) .author-report strong {
  color: var(--text);
}
.summary,
.prior,
.alerts {
  padding: 12px var(--page-gutter);
  font-size: 12px;
  line-height: 1.9;
  overflow-wrap: anywhere;
}
.summary {
  color: var(--muted);
}
b {
  color: var(--text);
  margin-right: 14px;
  font-size: 13px;
}
.prior,
.alerts {
  background: #fff8ec;
  color: #855619;
  max-height: 125px;
  overflow: auto;
  flex-shrink: 0;
}
.detail-drawer {
  color: var(--text);
  padding: 0;
  margin: 0 0 0 auto;
  width: min(830px, 96vw);
  max-width: 96vw;
  height: 100vh;
  max-height: 100vh;
  border: none;
  box-shadow: -8px 0 30px #1832531f;
}
.drawer-content {
  height: 100%;
  display: flex;
  flex-direction: column;
}
.post-log {
  overflow: auto;
  min-height: 0;
}
.post-log td {
  white-space: normal;
  overflow-wrap: anywhere;
  line-height: 1.6;
}
.post-log td:nth-child(2) {
  width: 200px;
}
.post-log td:last-child {
  width: 36%;
}
.detail-drawer::backdrop {
  background: #16294142;
}
.detail-drawer .summary {
  max-height: 32vh;
  overflow: auto;
}
</style>
