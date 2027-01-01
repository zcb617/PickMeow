<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue';
import ScheduleSettings from './ScheduleSettings.vue';
import DailyScheduleSettings, {
  guardScheduleEditor,
  type ScheduleEditor,
} from './DailyScheduleSettings.vue';
import type { Platform } from '../api/accounts';
import {
  collectionSettings,
  saveCollectionSettings,
  selectYoutubeCookies,
  selectBilibiliCookies,
  type CookieAction,
  testBrowser,
  type CollectionSettings,
} from '../api/browser';

const props = defineProps<{
  active: boolean;
  platform: Platform;
  channels?: { enabled: number; total: number };
  bilibiliChannels?: { enabled: number; total: number };
}>();
const emit = defineEmits<{ saved: [] }>();
const scopeLabels = { Articles: '长文', post: '短文' } as const;
const saved = ref<CollectionSettings>();
const draft = ref<CollectionSettings>();
const cookieAction = ref<CookieAction>();
const bilibiliCookieAction = ref<CookieAction>();
const pending = ref<'load' | 'test' | 'save' | 'pick' | null>(null);
const editor = ref<ScheduleEditor>();
const scroll = ref<HTMLDivElement>();
const browserSection = ref<HTMLElement>();
const xSection = ref<HTMLElement>();
const youtubeSection = ref<HTMLElement>();
const bilibiliSection = ref<HTMLElement>();
const sections = {
  browser: browserSection,
  x: xSection,
  youtube: youtubeSection,
  bilibili: bilibiliSection,
};
const error = ref<{ text: string; detail?: string }>();
const version = ref('');
const feedback = ref<'initial' | 'modified' | 'saved'>('initial');
const feedbackText = {
  initial: '修改后统一保存',
  modified: '有未保存的修改',
  saved: '配置已保存并生效',
};

function cloneSettings(data: CollectionSettings): CollectionSettings {
  return {
    ...data,
    settings: { ...data.settings },
    plan: {
      ...data.plan,
      times: [...data.plan.times],
      scope: [...data.plan.scope],
      post: { ...data.plan.post },
      youtube: { ...data.plan.youtube, times: [...data.plan.youtube.times] },
      bilibili: { ...data.plan.bilibili, times: [...data.plan.bilibili.times] },
    },
  };
}

const youtubeDaily = computed({
  get: () => ({
    enabled: draft.value?.plan.youtube.enabled ?? false,
    times: draft.value?.plan.youtube.times ?? [],
  }),
  set: value => {
    if (!draft.value) return;
    draft.value.plan.youtube = { ...draft.value.plan.youtube, ...value };
  },
});

const bilibiliDaily = computed({
  get: () => ({
    enabled: draft.value?.plan.bilibili.enabled ?? false,
    times: draft.value?.plan.bilibili.times ?? [],
  }),
  set: value => {
    if (draft.value) draft.value.plan.bilibili = { ...draft.value.plan.bilibili, ...value };
  },
});
async function chooseBilibiliCookies() {
  if (!draft.value || pending.value) return;
  pending.value = 'pick';
  try {
    const name = await selectBilibiliCookies();
    if (name === null) return;
    draft.value.bilibiliCookieName = name;
    bilibiliCookieAction.value = 'replace';
    modified();
  } catch (e) {
    error.value = { text: String(e) };
  } finally {
    pending.value = null;
  }
}
function clearBilibiliCookies() {
  if (!draft.value || pending.value) return;
  delete draft.value.bilibiliCookieName;
  bilibiliCookieAction.value = 'clear';
  modified();
}
function clearResult() {
  error.value = undefined;
  version.value = '';
}

function modified() {
  clearResult();
  feedback.value = 'modified';
}

async function locate(section: keyof typeof sections | Platform = props.platform) {
  await nextTick();
  const box = scroll.value;
  const target = sections[section].value;
  if (props.active && box && target) {
    box.scrollTop += target.getBoundingClientRect().top - box.getBoundingClientRect().top;
  }
}

async function chooseCookies() {
  if (!draft.value || pending.value) return;
  pending.value = 'pick';
  try {
    const name = await selectYoutubeCookies();
    if (name === null) return;
    draft.value.cookieName = name;
    cookieAction.value = 'replace';
    modified();
  } catch (e) {
    error.value = { text: String(e) };
  } finally {
    pending.value = null;
  }
}

function clearCookies() {
  if (!draft.value || pending.value) return;
  delete draft.value.cookieName;
  cookieAction.value = 'clear';
  modified();
}

function discard() {
  if (!saved.value || pending.value === 'save') return;
  cookieAction.value = undefined;
  bilibiliCookieAction.value = undefined;
  draft.value = cloneSettings(saved.value);
  editor.value = undefined;
  clearResult();
  feedback.value = 'initial';
}

function cancelEditor(event: KeyboardEvent) {
  if (
    event.key === 'Escape' &&
    !event.defaultPrevented &&
    !event.isComposing &&
    props.active &&
    !document.querySelector('dialog[open]')
  ) {
    event.preventDefault();
    if (editor.value) editor.value = undefined;
    else discard();
  }
}

onMounted(() => window.addEventListener('keydown', cancelEditor));
onUnmounted(() => window.removeEventListener('keydown', cancelEditor));

let loadVersion = 0;
async function load() {
  const token = ++loadVersion;
  pending.value = 'load';
  editor.value = undefined;
  clearResult();
  feedback.value = 'initial';
  try {
    const data = await collectionSettings();
    if (token !== loadVersion) return;
    cookieAction.value = undefined;
    bilibiliCookieAction.value = undefined;
    saved.value = cloneSettings(data);
    draft.value = cloneSettings(data);
    void locate();
  } catch (e) {
    if (token !== loadVersion) return;
    saved.value = undefined;
    draft.value = undefined;
    error.value = { text: `无法读取采集配置：${e}` };
  } finally {
    if (token === loadVersion) pending.value = null;
  }
}

watch(
  () => props.active,
  active => {
    if (active) void load();
  },
  { immediate: true },
);

watch(
  () => props.platform,
  () => {
    if (pending.value !== 'load') void locate();
  },
);

function showSaveError(detail: string) {
  const timeRequired = '启用定时采集需至少添加一个时间';
  if (detail.startsWith('日常浏览器：') || detail.startsWith('Docker 浏览器：')) {
    error.value = { text: '请检查浏览器地址', detail };
    void locate('browser');
  } else if (detail === timeRequired) {
    error.value = { text: '请添加长文采集时间', detail };
    void locate('x');
  } else if (detail === `YouTube：${timeRequired}`) {
    error.value = { text: '请添加视频采集时间', detail };
    void locate('youtube');
  } else if (detail === `B 站：${timeRequired}`) {
    error.value = { text: '启用 B 站定时采集需至少添加一个时间', detail };
    void locate('bilibili');
  } else {
    error.value = { text: detail };
  }
}

async function save(event: SubmitEvent) {
  if (!draft.value || pending.value || guardScheduleEditor(editor)) return;
  const fields = (event.currentTarget as HTMLFormElement).elements;
  for (const [name, text] of [
    ['post-interval', '短文间隔须为正整数'],
    ['post-batch-size', '短文每次采集人数须为正整数'],
  ] as const) {
    const field = fields.namedItem(name);
    if (field instanceof HTMLInputElement && !field.validity.valid) {
      error.value = { text };
      void locate('x');
      return;
    }
  }
  pending.value = 'save';
  clearResult();
  try {
    await saveCollectionSettings(draft.value, cookieAction.value, bilibiliCookieAction.value);
    cookieAction.value = undefined;
    bilibiliCookieAction.value = undefined;
    saved.value = cloneSettings(draft.value);
    feedback.value = 'saved';
    emit('saved');
  } catch (e) {
    showSaveError(String(e));
  } finally {
    pending.value = null;
  }
}

async function test() {
  if (!draft.value || pending.value) return;
  const settings = draft.value.settings;
  pending.value = 'test';
  clearResult();
  try {
    const result = await testBrowser(settings);
    if (draft.value?.settings === settings) version.value = result;
  } catch (e) {
    if (draft.value?.settings === settings) error.value = { text: String(e) };
  } finally {
    pending.value = null;
  }
}
</script>

<template>
  <form class="settings-panel" novalidate @submit.prevent="save">
    <div
      id="settings-content"
      ref="scroll"
      class="scroll config-body"
      tabindex="0"
      aria-label="全部采集配置"
      @change="modified"
    >
      <template v-if="draft">
        <section id="section-browser" ref="browserSection" class="section">
          <div class="row">
            <h2>浏览器连接</h2>
            <button type="button" class="push" :disabled="!!pending" @click="test">测试连接</button>
          </div>
          <div class="profile" :class="{ active: draft.settings.active === 'local' }">
            <label
              ><input
                v-model="draft.settings.active"
                type="radio"
                name="browser"
                value="local"
                :disabled="!!pending"
              />日常浏览器</label
            >
            <input
              v-model.trim="draft.settings.localUrl"
              type="url"
              aria-label="日常浏览器地址"
              placeholder="http://127.0.0.1:9222"
              spellcheck="false"
              autocomplete="off"
              :disabled="!!pending"
              @input="
                draft.settings.active = 'local';
                modified();
              "
            />
          </div>
          <div class="profile" :class="{ active: draft.settings.active === 'docker' }">
            <label
              ><input
                v-model="draft.settings.active"
                type="radio"
                name="browser"
                value="docker"
                :disabled="!!pending"
              />Docker浏览器</label
            >
            <input
              v-model.trim="draft.settings.dockerUrl"
              type="url"
              aria-label="Docker浏览器地址"
              placeholder="http://127.0.0.1:9223"
              spellcheck="false"
              autocomplete="off"
              :disabled="!!pending"
              @input="
                draft.settings.active = 'docker';
                modified();
              "
            />
          </div>
          <p aria-live="polite">
            <span v-if="version" class="ok"
              >{{ draft.settings.active === 'docker' ? 'Docker' : '日常' }} 浏览器 CDP 可用 ·
              {{ version }}</span
            >
            <span v-else-if="pending === 'test'"
              >正在检查 CDP 服务…{{
                draft.settings.active === 'local' ? ' 如 Chrome 提示授权，请在浏览器中确认。' : ''
              }}</span
            >
            <span v-else>两套地址分别保留，仅支持本机回环 HTTP 地址。测试连接不检查 X 登录。</span>
          </p>
        </section>
        <section id="section-x" ref="xSection" class="section" aria-labelledby="x-heading">
          <h2 id="x-heading">X 推特采集</h2>
          <div class="row scope" role="group" aria-label="采集范围">
            <h3>采集范围</h3>
            <label v-for="(label, key) in scopeLabels" :key="key"
              ><input
                v-model="draft.plan.scope"
                class="choice-control"
                type="checkbox"
                :value="key"
                :disabled="
                  !!pending || (draft.plan.scope.length === 1 && draft.plan.scope[0] === key)
                "
              />{{ label }}</label
            >
            <small>至少选一项。未勾选的类型不执行，定时设置会保留。</small>
          </div>
          <ScheduleSettings
            v-model="draft.plan"
            v-model:editor="editor"
            :disabled="!!pending"
            @update:model-value="modified"
          />
        </section>
        <section
          id="section-youtube"
          ref="youtubeSection"
          class="section"
          aria-labelledby="youtube-heading"
        >
          <h2 id="youtube-heading">YouTube 采集</h2>
          <DailyScheduleSettings
            id="daily-youtube"
            v-model="youtubeDaily"
            v-model:editor="editor"
            platform="youtube"
            time-label="普通视频"
            :disabled="!!pending"
            @update:model-value="modified"
          >
            <p v-if="channels">参与定时采集的频道：{{ channels.enabled }} / {{ channels.total }}</p>
            <p>仅采集普通视频。每个频道首次回溯 90 天，之后从各自上次成功的位置继续。</p>
          </DailyScheduleSettings>
          <div class="setting-part">
            <div class="row scope">
              <h3>Cookies 登录凭证</h3>
              <button type="button" :disabled="!!pending" @click="chooseCookies">选择文件</button>
              <span class="cookie-name">{{ draft.cookieName ?? '未选择文件' }}</span>
              <button
                v-if="draft.cookieName"
                type="button"
                :disabled="!!pending"
                @click="clearCookies"
              >
                清除
              </button>
            </div>
            <p>仅保存文件路径。原文件更新后，下次采集自动使用新内容。清除配置不会删除原文件。</p>
          </div>
          <div class="setting-part">
            <div class="row scope">
              <h3>PO Token 验证</h3>
              <label>
                <input
                  v-model="draft.plan.youtube.poToken"
                  class="choice-control"
                  type="checkbox"
                  :disabled="!!pending"
                  @change="modified"
                />
                采集时自动启动 PO Token 服务
              </label>
            </div>
            <p>
              默认不勾选。勾选后，每次定时采集、手动采集或同步互动前将在后台启动本地 PO Token
              服务，任务结束后自动关闭；启动失败将中止本次采集并提示原因。
            </p>
          </div>
          <div class="setting-part">
            <div class="row scope">
              <h3>没有字幕时，</h3>
              <label>
                <input
                  v-model="draft.plan.youtube.useGpu"
                  class="choice-control"
                  type="checkbox"
                  :disabled="!!pending"
                  @change="modified"
                />
                使用 GPU 音频转逐字稿
              </label>
            </div>
            <p>默认不勾选，使用 CPU。勾选后使用 GPU。</p>
          </div>
        </section>
        <section
          id="section-bilibili"
          ref="bilibiliSection"
          class="section"
          aria-labelledby="bilibili-heading"
        >
          <h2 id="bilibili-heading">B 站采集</h2>
          <DailyScheduleSettings
            id="daily-bilibili"
            v-model="bilibiliDaily"
            v-model:editor="editor"
            platform="bilibili"
            time-label="普通视频"
            :disabled="!!pending"
            @update:model-value="modified"
          >
            <p v-if="bilibiliChannels">
              参与定时采集的 UP 主：{{ bilibiliChannels.enabled }} / {{ bilibiliChannels.total }}
            </p>
            <p>
              普通单视频自动采集逐字稿；多 P 视频选集仅保存元数据与封面占位，不自动转写。每个 UP
              主首次回溯 90 天，之后从各自上次成功的位置继续。
            </p>
          </DailyScheduleSettings>
          <div class="setting-part">
            <div class="row scope">
              <h3>Cookies 登录凭证</h3>
              <button type="button" :disabled="!!pending" @click="chooseBilibiliCookies">
                选择文件</button
              ><span class="cookie-name">{{ draft.bilibiliCookieName ?? '未选择文件' }}</span
              ><button
                v-if="draft.bilibiliCookieName"
                type="button"
                :disabled="!!pending"
                @click="clearBilibiliCookies"
              >
                清除
              </button>
            </div>
            <p>
              仅保存文件路径。原文件更新后，下次采集自动使用新内容。清除配置不会删除原文件。与
              YouTube Cookies 严格隔离，不使用 PO Token。
            </p>
          </div>
          <div class="setting-part">
            <div class="row scope">
              <h3>没有字幕时，</h3>
              <label
                ><input
                  v-model="draft.plan.bilibili.useGpu"
                  class="choice-control"
                  type="checkbox"
                  :disabled="!!pending"
                  @change="modified"
                />使用 GPU 音频转逐字稿</label
              >
            </div>
            <p>
              默认不勾选，使用 CPU。勾选后使用 GPU（与 YouTube 共用单任务转写保护，防止显存溢出）。
            </p>
          </div>
        </section>
      </template>
      <button v-else-if="!pending" type="button" @click="load">重新加载</button>
    </div>
    <footer class="config-foot">
      <span
        id="config-feedback"
        :role="error ? 'alert' : 'status'"
        :class="{ warn: error, ok: !error && feedback === 'saved' }"
        :title="error?.detail"
        :aria-description="error?.detail"
        >{{ error?.text ?? feedbackText[feedback] }}</span
      >
      <div class="buttons push">
        <button type="button" :disabled="pending === 'save' || !draft" @click="discard">
          放弃修改
        </button>
        <button type="submit" class="primary" :disabled="!!pending || !draft">保存配置</button>
      </div>
    </footer>
  </form>
</template>
