<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue';
import SettingSwitch from './SettingSwitch.vue';
import { aboutInfo, openProjectHome } from './api/about';
import {
  startupSettings,
  updateStartupSettings,
  type StartupStateDto,
  type UpdateStartupRequest,
} from './api/startup';
import type { WindowSettingsDto } from './api/window';
import { syncSettings, updateSyncSettings, type SyncSettingsDto } from './api/sync';

import type { UpdatesController } from './useUpdates';
import type { YtdUpdatesController } from './useYtdUpdates';

const props = defineProps<{
  windowPreferences: WindowSettingsDto;
  windowBusy: boolean;
  windowError: string;
  updates: UpdatesController;
  ytdUpdates: YtdUpdatesController;
}>();
const emit = defineEmits<{ windowToggle: [key: keyof WindowSettingsDto] }>();
const floatYoutubeLabel = '切换页面时自动以小窗继续播放视频';

const {
  update,
  pending: updatePending,
  updateError,
  phase,
  button,
  latest,
  badge,
  toggle,
  setInterval,
  check,
  act,
} = props.updates;
const {
  status: ytd,
  error: ytdError,
  busy: ytdBusy,
  check: checkYtd,
  update: updateYtd,
} = props.ytdUpdates;
const ytdTag = computed(() => {
  const status = ytd.value;
  if (!status) return { text: '尚未检测', kind: '' };
  if (status.phase === 'checking') return { text: '检查中…', kind: 'info' };
  if (status.phase === 'updating') return { text: '正在更新…', kind: 'info' };
  if (status.compatibility === 'missing') return { text: '未安装', kind: 'warn' };
  if (status.compatibility === 'incompatible') return { text: '版本不兼容', kind: 'warn' };
  if (status.updateAvailable)
    return { text: `可更新至 ${status.latestVersion ?? ''}`, kind: 'info' };
  if (status.compatibility === 'updateRecommended') return { text: '建议升级', kind: 'warn' };
  if (status.phase === 'failed') return { text: '检查失败', kind: 'warn' };
  if (status.compatibility === 'unknown') return { text: '无法识别版本', kind: 'warn' };
  return { text: status.phase === 'current' ? '已是最新' : '版本兼容', kind: 'ok' };
});
type IntervalKey = 'checkIntervalHours' | 'ytdCheckIntervalHours';
const intervalDraft = reactive({ checkIntervalHours: '', ytdCheckIntervalHours: '' });
const intervalErrors = reactive({ checkIntervalHours: '', ytdCheckIntervalHours: '' });
for (const key of ['checkIntervalHours', 'ytdCheckIntervalHours'] as const) {
  watch(
    () => update.value?.settings[key],
    value => {
      if (value !== undefined) intervalDraft[key] = String(value);
    },
    { immediate: true },
  );
}
async function toggleSetting(
  key: 'autoCheck' | 'autoDownload' | 'ytdAutoCheck' | 'ytdAutoDownload',
  event: Event,
) {
  const input = event.target as HTMLInputElement;
  await toggle(key);
  input.checked = update.value?.settings[key] ?? false;
}
function validateInterval(key: IntervalKey) {
  const value = Number(intervalDraft[key]);
  const valid =
    String(intervalDraft[key]).trim() !== '' &&
    Number.isInteger(value) &&
    value > 0 &&
    value <= 4294967295;
  intervalErrors[key] = valid ? '' : '请输入大于 0 的整数小时。';
  return valid;
}
async function saveInterval(key: IntervalKey) {
  if (!validateInterval(key)) return;
  await setInterval(key, Number(intervalDraft[key]));
  const value = update.value?.settings[key];
  if (value !== undefined) intervalDraft[key] = String(value);
}
function summary(ytd = false) {
  const settings = update.value?.settings;
  if (!settings) return '';
  const enabled = ytd ? settings.ytdAutoCheck : settings.autoCheck;
  const hours = ytd ? settings.ytdCheckIntervalHours : settings.checkIntervalHours;
  return enabled
    ? `启动 30 秒后检查一次，之后每 ${hours} 小时检查；${ytd ? '更新沿用现有流程。' : '安装仍需手动确认。'}`
    : '自动检查已关闭：不进行启动或定期检查，仍可手动检查；原有设置保留。';
}
const about = ref<Awaited<ReturnType<typeof aboutInfo>>>();
const aboutError = ref('');
const projectError = ref('');
const openingProject = ref(false);
// CHANGELOG.md 使用二级标题分隔版本，正文只按纯文本展示。
const localReleases = (__DESKTOP_CHANGELOG__ ?? '')
  .split(/^##[ \t]+/m)
  .slice(1)
  .map(section => {
    const [version, ...notes] = section.split('\n');
    return { version: version.trim(), notes: notes.join('\n').trim() };
  });
const releases = computed(() => [...(update.value?.releases ?? []), ...localReleases]);
const platformNames: Record<string, string> = {
  linux: 'Linux',
  macos: 'macOS',
  windows: 'Windows',
};
const productVersion = computed(() => {
  const info = about.value;
  if (!info) return '';
  return info.development
    ? `${info.version}-dev${info.revision ? `.${info.revision}` : ''}`
    : info.version;
});

onMounted(async () => {
  try {
    about.value = await aboutInfo();
  } catch (reason) {
    aboutError.value = `无法读取版本信息：${reason}`;
  }
});

async function openGitHub() {
  if (openingProject.value) return;
  openingProject.value = true;
  try {
    await openProjectHome();
    projectError.value = '';
  } catch (reason) {
    projectError.value = String(reason);
  } finally {
    openingProject.value = false;
  }
}

const state = ref<StartupStateDto>();
const busy = ref(false);
const error = ref('');
const disabled = computed(() => busy.value || state.value?.availability !== 'available');
const autoStart = computed(() => state.value?.autoStart ?? false);
const startMinimized = computed(() => state.value?.startMinimized ?? false);

async function refresh() {
  try {
    state.value = await startupSettings();
  } catch (reason) {
    error.value ||= String(reason);
  }
}
onMounted(refresh);

async function save(request: UpdateStartupRequest) {
  if (disabled.value) return;
  busy.value = true;
  error.value = '';
  try {
    state.value = await updateStartupSettings(request);
  } catch (reason) {
    error.value = String(reason);
    await refresh();
  } finally {
    busy.value = false;
  }
}

const syncLoading = ref(true);
const syncError = ref('');
const articleTimeoutSeconds = ref<number | string>('');
const videoMaxMiB = ref<number | string>('');
const syncSaved = ref<SyncSettingsDto>();
const maxSyncValue = 0xffff_ffff;

function assignSyncSettings(settings: SyncSettingsDto) {
  syncSaved.value = settings;
  articleTimeoutSeconds.value = settings.articleTimeoutSeconds;
  videoMaxMiB.value = settings.videoMaxMiB;
}

onMounted(async () => {
  try {
    assignSyncSettings(await syncSettings());
  } catch (reason) {
    syncError.value = String(reason);
  } finally {
    syncLoading.value = false;
  }
});

let syncTimer: number | undefined;
let saving = false;
let pending: SyncSettingsDto | undefined;

function scheduleSyncSave() {
  syncError.value = '';
  window.clearTimeout(syncTimer);
  syncTimer = window.setTimeout(saveSyncSettings, 500);
}

async function saveSyncSettings() {
  window.clearTimeout(syncTimer);
  syncTimer = undefined;
  const seconds = articleTimeoutSeconds.value;
  const size = videoMaxMiB.value;
  const positive = (value: number | string): value is number =>
    typeof value === 'number' && Number.isInteger(value) && value > 0 && value <= maxSyncValue;
  if (!positive(seconds) || !positive(size)) {
    syncError.value = `同步参数须为 1 到 ${maxSyncValue} 的整数，修改未保存。`;
    return;
  }
  syncError.value = '';
  pending = { articleTimeoutSeconds: seconds, videoMaxMiB: size };
  if (saving) return;
  // Keep editing enabled; an older response must never overwrite a newer input.
  saving = true;
  try {
    while (pending) {
      const next = pending;
      pending = undefined;
      if (
        next.articleTimeoutSeconds === syncSaved.value?.articleTimeoutSeconds &&
        next.videoMaxMiB === syncSaved.value?.videoMaxMiB
      ) {
        continue;
      }
      try {
        syncSaved.value = await updateSyncSettings(next);
      } catch (reason) {
        if (!pending) syncError.value = `同步参数保存失败：${reason}`;
      }
    }
  } finally {
    saving = false;
  }
}

onBeforeUnmount(() => {
  if (syncTimer !== undefined) void saveSyncSettings();
});
</script>

<template>
  <main>
    <header>
      <strong>系统设置</strong>
    </header>
    <div class="container">
      <section aria-labelledby="startup-heading">
        <div class="heading">
          <h2 id="startup-heading">启动管理</h2>
          <span v-if="state?.availability === 'non_release'">仅正式版可用</span>
          <span v-else-if="state?.availability === 'unsupported_platform'">当前系统暂不支持</span>
        </div>
        <div class="card">
          <div class="row" :class="{ disabled }">
            <h3>开机自动启动</h3>
            <SettingSwitch
              label="开机自动启动"
              :enabled="autoStart"
              :disabled="disabled"
              @toggle="save({ autoStart: !autoStart, startMinimized: false })"
            />
          </div>
          <div class="row child" :class="{ disabled: disabled || !autoStart }">
            <h3>启动时最小化到托盘</h3>
            <SettingSwitch
              label="启动时最小化到托盘"
              :enabled="startMinimized"
              :disabled="disabled || !autoStart"
              @toggle="save({ autoStart, startMinimized: !startMinimized })"
            />
          </div>
        </div>
        <p v-if="error" role="alert">{{ error }}</p>
      </section>
      <section aria-labelledby="window-heading">
        <div class="heading">
          <h2 id="window-heading">窗口行为</h2>
        </div>
        <div class="card window-settings">
          <div class="row" :class="{ disabled: windowBusy }">
            <h3>关闭窗口时最小化到托盘</h3>
            <SettingSwitch
              label="关闭窗口时最小化到托盘"
              :enabled="windowPreferences.closeToTray"
              :disabled="windowBusy"
              @toggle="emit('windowToggle', 'closeToTray')"
            />
          </div>
          <div class="row" :class="{ disabled: windowBusy }">
            <h3>{{ floatYoutubeLabel }}</h3>
            <SettingSwitch
              :label="floatYoutubeLabel"
              :enabled="windowPreferences.floatYoutubePlayback"
              :disabled="windowBusy"
              @toggle="emit('windowToggle', 'floatYoutubePlayback')"
            />
          </div>
        </div>
        <p v-if="windowError" role="alert">{{ windowError }}</p>
      </section>
      <section aria-labelledby="sync-heading">
        <div class="heading">
          <h2 id="sync-heading">同步参数</h2>
        </div>
        <div
          class="card sync-settings"
          @input="scheduleSyncSave"
          @change="saveSyncSettings"
          @keydown.enter.prevent="saveSyncSettings"
        >
          <label class="row">
            单篇文章同步超时时间（秒）
            <input
              v-model.number="articleTimeoutSeconds"
              type="number"
              min="1"
              :max="maxSyncValue"
              step="1"
              required
              :disabled="syncLoading"
            />
          </label>
          <label class="row">
            单个视频同步最大磁盘空间（MiB）
            <input
              v-model.number="videoMaxMiB"
              type="number"
              min="1"
              :max="maxSyncValue"
              step="1"
              required
              :disabled="syncLoading"
            />
          </label>
        </div>
        <p v-if="syncError" role="alert">{{ syncError }}</p>
      </section>
      <section aria-labelledby="updates-heading">
        <h2 id="updates-heading">更新设置</h2>
        <div class="card update-card">
          <div class="row updates">
            <div class="update-details">
              <h3>
                拾喵客户端
                <em v-if="badge" :class="{ current: phase === 'current' }">{{ badge }}</em>
              </h3>
              <div class="options">
                <label
                  ><input
                    type="checkbox"
                    class="choice-control"
                    aria-label="拾喵自动检查更新"
                    :checked="update?.settings.autoCheck"
                    :disabled="!update || updatePending"
                    @change="toggleSetting('autoCheck', $event)"
                  />自动检查更新</label
                >
                <label
                  ><input
                    type="checkbox"
                    class="choice-control"
                    aria-label="拾喵自动下载新版本"
                    :checked="update?.settings.autoDownload"
                    :disabled="!update || updatePending || !update.settings.autoCheck"
                    @change="toggleSetting('autoDownload', $event)"
                  />自动下载新版本</label
                >
                <label class="interval">
                  每
                  <input
                    v-model="intervalDraft.checkIntervalHours"
                    type="number"
                    min="1"
                    max="4294967295"
                    step="1"
                    required
                    aria-label="拾喵检查间隔（小时）"
                    aria-describedby="app-interval-error"
                    :aria-invalid="!!intervalErrors.checkIntervalHours"
                    :disabled="!update || updatePending || !update.settings.autoCheck"
                    @input="validateInterval('checkIntervalHours')"
                    @change="saveInterval('checkIntervalHours')"
                  />
                  小时检查
                </label>
              </div>
              <p class="config-summary">{{ summary() }}</p>
              <p
                v-if="intervalErrors.checkIntervalHours"
                id="app-interval-error"
                class="field-error"
                role="alert"
              >
                {{ intervalErrors.checkIntervalHours }}
              </p>
            </div>
            <div class="controls">
              <span v-if="phase === 'downloading'"
                >{{ latest }}　<progress max="100" :value="update?.percent" />
                {{ update?.percent }}%</span
              >
              <span v-if="phase === 'ready'">{{ latest }} 已下载</span>
              <button
                v-if="['available', 'downloading', 'ready', 'installing'].includes(phase)"
                type="button"
                :disabled="updatePending || phase === 'downloading' || phase === 'installing'"
                @click="check"
              >
                检查更新
              </button>
              <button
                type="button"
                :class="{ primary: phase === 'available' || phase === 'ready' }"
                :disabled="
                  !update || updatePending || phase === 'checking' || phase === 'installing'
                "
                @click="act"
              >
                {{ button }}
              </button>
            </div>
          </div>
          <div class="row updates ytd-row">
            <div class="update-details">
              <h3>
                视频采集引擎（ytd）
                <em v-if="ytd?.distribution === 'source'" class="installed">源码版</em>
                <em :class="ytdTag.kind">{{ ytdTag.text }}</em>
              </h3>
              <div v-if="ytd" class="update-meta">
                {{ ytd.installedVersion ? `当前版本 ${ytd.installedVersion}` : '未检测到本地 ytd' }}
                <span>　·　推荐 {{ ytd.recommendedVersion }}+</span>
                <span v-if="ytd.latestVersion && ytd.latestVersion !== ytd.installedVersion">
                  　·　最新版本 {{ ytd.latestVersion }}
                </span>
              </div>
              <div class="options">
                <label
                  ><input
                    type="checkbox"
                    class="choice-control"
                    aria-label="YTD自动检查更新"
                    :checked="update?.settings.ytdAutoCheck"
                    :disabled="!update || updatePending"
                    @change="toggleSetting('ytdAutoCheck', $event)"
                  />自动检查更新</label
                >
                <label
                  ><input
                    type="checkbox"
                    class="choice-control"
                    aria-label="YTD自动下载新版本"
                    :checked="update?.settings.ytdAutoDownload"
                    :disabled="!update || updatePending || !update.settings.ytdAutoCheck"
                    @change="toggleSetting('ytdAutoDownload', $event)"
                  />自动下载新版本</label
                >
                <label class="interval">
                  每
                  <input
                    v-model="intervalDraft.ytdCheckIntervalHours"
                    type="number"
                    min="1"
                    max="4294967295"
                    step="1"
                    required
                    aria-label="YTD检查间隔（小时）"
                    aria-describedby="ytd-interval-error"
                    :aria-invalid="!!intervalErrors.ytdCheckIntervalHours"
                    :disabled="!update || updatePending || !update.settings.ytdAutoCheck"
                    @input="validateInterval('ytdCheckIntervalHours')"
                    @change="saveInterval('ytdCheckIntervalHours')"
                  />
                  小时检查
                </label>
              </div>
              <p class="config-summary">{{ summary(true) }}</p>
              <p
                v-if="intervalErrors.ytdCheckIntervalHours"
                id="ytd-interval-error"
                class="field-error"
                role="alert"
              >
                {{ intervalErrors.ytdCheckIntervalHours }}
              </p>
            </div>
            <div class="controls">
              <button type="button" :disabled="ytdBusy" @click="checkYtd">
                {{
                  ytd?.phase === 'checking'
                    ? '正在检查…'
                    : ytd?.compatibility === 'missing'
                      ? '重新检测'
                      : ytd?.canSelfUpdate || ytd?.phase === 'updating'
                        ? '重新检查'
                        : '检查更新'
                }}
              </button>
              <button
                v-if="ytd?.canSelfUpdate || ytd?.phase === 'updating'"
                type="button"
                class="primary"
                :disabled="ytdBusy"
                @click="updateYtd"
              >
                {{ ytd?.phase === 'updating' ? '正在更新…' : '更新 ytd' }}
              </button>
            </div>
          </div>
        </div>
        <p v-if="updateError || update?.error" role="alert">{{ updateError || update?.error }}</p>
        <p v-if="ytdError || ytd?.error" role="alert">{{ ytdError || ytd?.error }}</p>
        <p v-else-if="ytd?.message" class="update-message">{{ ytd.message }}</p>
      </section>
      <section aria-labelledby="about-heading">
        <div class="heading">
          <h2 id="about-heading">关于拾喵</h2>
          <button class="project-link" type="button" :disabled="openingProject" @click="openGitHub">
            GitHub 项目
            <svg viewBox="0 0 16 16" aria-hidden="true">
              <path d="M4 12 12 4M4 4h8v8" />
            </svg>
          </button>
        </div>
        <div class="card">
          <dl v-if="about" class="about-info">
            <div class="row">
              <dt>当前版本</dt>
              <dd>{{ productVersion }}</dd>
            </div>
            <div class="row">
              <dt>最新版本</dt>
              <dd class="latest" :class="{ newer: badge && phase !== 'current' }">
                {{ latest
                }}<em v-if="badge" :class="{ current: phase === 'current' }">{{ badge }}</em>
              </dd>
            </div>
            <div class="row">
              <dt>ytd 推荐版本</dt>
              <dd>{{ ytd ? `${ytd.recommendedVersion}+` : '尚未检测' }}</dd>
            </div>
            <div class="row">
              <dt>构建编号</dt>
              <dd>{{ about.revision ?? '未记录' }}</dd>
            </div>
            <div class="row">
              <dt>运行平台</dt>
              <dd>{{ platformNames[about.os] ?? about.os }} ({{ about.arch }})</dd>
            </div>
          </dl>
          <div class="changelog">
            <h3>更新日志</h3>
            <div v-if="releases.length">
              <div
                v-for="release in releases"
                :key="release.version"
                class="release"
                :class="{ fresh: release.version === latest && release.version !== about?.version }"
              >
                <div class="version-label">
                  <strong>{{ release.version }}</strong>
                  <em v-if="release.version === about?.version" class="installed">当前</em>
                  <em v-else-if="release.version === latest">最新</em>
                </div>
                <p>{{ release.notes }}</p>
              </div>
            </div>
            <p v-else>此构建未附带更新日志。</p>
          </div>
        </div>
        <p v-if="aboutError" role="alert">{{ aboutError }}</p>
        <p v-if="projectError" role="alert">{{ projectError }}</p>
      </section>
    </div>
  </main>
</template>

<style scoped>
.container {
  flex: 1;
  overflow-y: auto;
  padding: 18px var(--page-gutter) 28px;
  display: grid;
  align-content: start;
  gap: 18px;
}
section {
  display: flex;
  flex-direction: column;
  gap: 7px;
}
.heading,
.row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}
h2 {
  margin: 0;
  font-size: 15px;
  font-weight: 600;
  line-height: 1.35;
  color: var(--text);
}
.heading span {
  font-size: 11px;
  font-weight: 500;
  padding: 1px 7px;
  border-radius: 999px;
  background: #fff3da;
  color: #8f530b;
}
.card {
  background: white;
  border: 1px solid var(--line);
  border-radius: 8px;
  box-shadow: 0 1px 2px rgb(18 34 56 / 3%);
  overflow: hidden;
}
.row {
  min-height: 38px;
  padding: 8px 14px;
}
.row:hover:not(.disabled) {
  background: #fafcff;
}
h3 {
  margin: 0;
  font-size: 13px;
  font-weight: 500;
}
.child {
  position: relative;
  min-height: 36px;
  padding: 7px 14px 7px 32px;
  background: #fafbfd;
  border-top: 1px solid #edf1f7;
}
.child:hover:not(.disabled) {
  background: #f5f9ff;
}
.child::before {
  content: '';
  position: absolute;
  left: 16px;
  top: 0;
  bottom: 50%;
  width: 9px;
  border-left: 1.5px solid #cfd9e6;
  border-bottom: 1.5px solid #cfd9e6;
  border-bottom-left-radius: 4px;
}
.child h3 {
  font-size: 12.5px;
  font-weight: 400;
}
.disabled {
  background: #fbfcfe;
  color: #8c99aa;
}
.row .switch {
  gap: 7px;
  flex: none;
}
.row .switch[aria-checked='false']:enabled {
  color: #64748b;
}
.row :deep(.switch[aria-checked='false']:enabled i) {
  background: #b8c3d1;
}
.sync-settings label {
  font-size: 13px;
  font-weight: 500;
}
.sync-settings input {
  width: 9em;
}
.window-settings .row + .row,
.sync-settings .row + .row,
.about-info + .changelog {
  border-top: 1px solid #edf1f7;
}
.project-link {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  padding: 1px 0;
  border: none;
  background: transparent;
  color: var(--accent);
}
.project-link:hover {
  text-decoration: underline;
}
.project-link svg {
  width: 14px;
  height: 14px;
}
.about-info {
  display: grid;
  grid-template-columns: repeat(5, minmax(0, 1fr));
  margin: 0;
  padding: 14px 0;
}
.about-info .row {
  display: block;
  padding: 0 14px;
  background: none;
}
.about-info .row + .row {
  border-left: 1px solid #edf1f7;
}
.about-info dt,
.changelog h3 {
  color: var(--muted);
  font-size: 12px;
}
.about-info dd {
  margin: 3px 0 0;
  font-size: 14px;
  font-weight: 500;
  font-variant-numeric: tabular-nums;
  overflow-wrap: anywhere;
}
.update-details {
  display: grid;
  gap: 8px;
}
.update-details h3 {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 7px;
}
.ytd-row {
  border-top: 1px solid #edf1f7;
}
.update-meta,
.update-message {
  font-size: 12px;
  color: var(--muted);
}
.update-message {
  margin: 0;
  padding: 7px 11px;
}
em.warn {
  background: #fff3da;
  color: #8f530b;
}
em.ok {
  background: #e8f6f0;
  color: #167052;
}
.updates,
.options,
.controls,
.latest,
.options label {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 7px;
}
.options {
  gap: 18px;
}
.options .interval {
  gap: 5px;
}
.interval input {
  width: 54px;
  padding: 3px 5px;
  border: 1px solid #cbd5e1;
  border-radius: 4px;
  background: #fff;
  color: var(--text);
  font: inherit;
  text-align: center;
}
.options label:has(input:disabled) {
  color: #9aa5b4;
  cursor: not-allowed;
}
.interval input:disabled {
  background: #f3f5f8;
  border-color: #e1e6ed;
  color: #9aa5b4;
}
.interval input[aria-invalid='true'] {
  border-color: #c2453c;
}
.config-summary {
  margin: 0;
  font-size: 11px;
  color: var(--muted);
}
.field-error {
  margin: 0;
  font-size: 11px;
  color: #b33730;
}
.options label {
  cursor: pointer;
}
.controls {
  margin-left: auto;
  gap: 10px;
  font-size: 12px;
  color: var(--muted);
}
.controls progress {
  width: 98px;
  accent-color: var(--accent);
  vertical-align: middle;
}
.controls button {
  padding: 4px 11px;
  border: 1px solid #d3deea;
  background: white;
  color: var(--accent);
  border-radius: 6px;
  font-size: 13px;
}
.controls button.primary {
  background: var(--accent);
  color: white;
  border-color: var(--accent);
}
.controls button:enabled:hover {
  filter: brightness(0.94);
}
.about-info dd.newer {
  color: #115993;
  font-weight: 650;
}
em {
  font-size: 11px;
  font-weight: 500;
  font-style: normal;
  color: #125991;
  background: #e5f1ff;
  padding: 1px 6px;
  border-radius: 4px;
  white-space: nowrap;
}
em.current {
  background: #e8f6f0;
  color: #167052;
}
em.installed {
  color: #697c92;
  background: #edf1f6;
}
.version-label {
  flex: none;
  display: grid;
  grid-template-columns: max-content;
  gap: 4px;
}
.version-label em {
  width: 100%;
  padding: 1px 0;
  text-align: center;
  line-height: 16px;
}
.release.fresh {
  padding: 9px 7px;
  margin: -4px -7px 0;
  border-radius: 5px;
  background: #eef6ff;
}
@media (max-width: 740px) {
  .about-info {
    grid-template-columns: repeat(2, minmax(0, 1fr));
    row-gap: 16px;
  }
  .about-info .row:nth-child(3) {
    border: 0;
  }
}
.changelog,
.release {
  display: flex;
  align-items: baseline;
  gap: 14px;
}
.release {
  display: grid;
  grid-template-columns: minmax(52px, max-content) minmax(0, 1fr);
  gap: 10px;
}
.version-label {
  justify-self: start;
}
.changelog {
  padding: 12px 14px;
  background: #fafbfd;
}
.changelog h3 {
  flex: none;
}
.release + .release {
  margin-top: 14px;
}
.release strong {
  color: var(--accent);
  font-size: 12px;
}
.changelog p {
  margin: 0;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
[role='alert'] {
  margin: 0;
  padding: 7px 11px;
  border-radius: 6px;
  background: #fff2d8;
  color: #92530b;
  font-size: 12px;
}
</style>
