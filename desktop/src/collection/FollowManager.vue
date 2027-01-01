<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from 'vue';
import {
  editFollow,
  follow,
  listFollows,
  openProfile,
  parseProfile,
  previewBilibiliProfile,
  refreshBilibiliProfile,
  type BilibiliProfile,
  refreshYoutubeProfile,
  setCollectionEnabled,
  unfollow,
  type Follow,
  type Platform,
  type Profile,
} from '../api/accounts';
import { collectionSettings, type SchedulePlan } from '../api/browser';
import SelectBox from '../SelectBox.vue';
import { openBilibiliChannel } from '../api/bilibili';
import { bilibiliScheduleSummary } from './bilibiliView';
import { youtubeScheduleSummary } from './youtubeView';

const props = defineProps<{ active: boolean }>();
const emit = defineEmits<{
  collect: [handle: string];
  view: [handle: string];
  collectYoutube: [accountId: number];
  openYoutubeVideos: [accountId: number];
  openYoutubeSettings: [];
  youtubeProfileChanged: [];
  collectBilibili: [accountId: number];
  openBilibiliVideos: [accountId: number];
  openBilibiliSettings: [];
  bilibiliProfileChanged: [];
  platformChanged: [platform: Platform | 'all'];
  count: [label: string];
}>();
const rosterEl = ref<HTMLElement>();
const editor = ref<HTMLDialogElement>();
const rows = ref<Follow[]>([]);
const loading = ref(false);
const busy = ref(false);
const error = ref('');
const formError = ref('');
const feedback = ref('');
watch(feedback, (message, _, cleanup) => {
  if (!message) return;
  const timer = setTimeout(() => (feedback.value = ''), 3200);
  cleanup(() => clearTimeout(timer));
});
const query = ref('');
const platform = ref<Platform | 'all'>('all');
watch(platform, value => emit('platformChanged', value));
const status = ref('');
const statusOptions = [
  { value: '', label: '全部状态' },
  { value: '已启用', label: '已启用' },
  { value: '已暂停', label: '已暂停' },
];
const labels = { all: '全部', x: 'X', youtube: 'YouTube', bilibili: 'B 站' };
const tabs = ['all', 'x', 'youtube', 'bilibili'] as const;
const count = (key: typeof platform.value) =>
  key === 'all' ? rows.value.length : rows.value.filter(a => a.platform === key).length;
const state = (a: Follow) => (a.enabled ? '已启用' : '已暂停');
const youtubePlan = ref<SchedulePlan['youtube']>();
const bilibiliPlan = ref<SchedulePlan['bilibili']>();
const enabledBilibili = computed(
  () => rows.value.filter(a => a.platform === 'bilibili' && a.enabled).length,
);
const enabledChannels = computed(
  () => rows.value.filter(a => a.platform === 'youtube' && a.enabled).length,
);
const visible = computed(() => {
  const terms = query.value.toLowerCase().trim().split(/\s+/);
  return rows.value.filter(a => {
    if (platform.value !== 'all' && platform.value !== a.platform) return false;
    if (status.value && status.value !== state(a)) return false;
    const text = `${a.name} @${a.handle} ${a.notes}`.toLowerCase();
    return terms.every(term => text.includes(term));
  });
});
const countLabel = computed(() => (loading.value || error.value ? '—' : String(rows.value.length)));
watch(countLabel, label => emit('count', label), { immediate: true });

async function reload() {
  loading.value = true;
  error.value = '';
  try {
    rows.value = await listFollows();
  } catch (e) {
    rows.value = [];
    error.value = `无法加载关注名单：${e}`;
  } finally {
    loading.value = false;
  }
}
onMounted(reload);
watch(
  () => props.active,
  async (active, _, cleanup) => {
    if (!active) return;
    if (!loading.value) void reload();
    let stale = false;
    cleanup(() => {
      stale = true;
    });
    youtubePlan.value = undefined;
    try {
      const data = await collectionSettings();
      if (!stale) {
        youtubePlan.value = data.plan.youtube;
        bilibiliPlan.value = data.plan.bilibili;
      }
    } catch {
      // The configuration page provides the actionable error; keep roster actions available.
    }
  },
  { immediate: true },
);
const action = ref<'add' | 'edit' | 'remove'>('add');
const current = ref<Follow>();
const url = ref('');
const name = ref('');
const notes = ref('');
const youtubeEnabled = ref(false);
const bilibiliEnabled = ref(false);
const bilibiliPreview = ref<BilibiliProfile>();
const previewLoading = ref(false);
const previewRevision = ref(0);
const preview = ref<Profile>();
const parseError = ref('');
watch([url, previewRevision], ([value], _, cleanup) => {
  preview.value = undefined;
  bilibiliPreview.value = undefined;
  youtubeEnabled.value = false;
  bilibiliEnabled.value = false;
  parseError.value = '';
  previewLoading.value = /space\.bilibili\.com/i.test(value);
  if (!value) return;
  let stale = false;
  const timer = setTimeout(async () => {
    try {
      const parsed = await parseProfile(value);
      if (stale) return;
      if (parsed.platform === 'bilibili') {
        previewLoading.value = true;
        const profile = await previewBilibiliProfile(value);
        if (stale) return;
        bilibiliPreview.value = profile;
      }
      preview.value = parsed;
    } catch (e) {
      if (!stale) parseError.value = String(e);
    } finally {
      if (!stale) previewLoading.value = false;
    }
  }, 180);
  cleanup(() => {
    stale = true;
    clearTimeout(timer);
  });
});

async function showForm(mode: typeof action.value, account?: Follow) {
  formError.value = feedback.value = '';
  current.value = account;
  action.value = mode;
  url.value = '';
  name.value = account?.name ?? '';
  notes.value = account?.notes ?? '';
  await nextTick();
  editor.value?.showModal();
}

const refreshing = ref<number>();
const profileError = ref<{ id: number; message: string }>();
async function refreshProfile(id: number, added = false) {
  refreshing.value = id;
  profileError.value = undefined;
  feedback.value = '';
  const bilibili = rows.value.find(row => row.id === id)?.platform === 'bilibili';
  try {
    if (bilibili) {
      await refreshBilibiliProfile(id);
      emit('bilibiliProfileChanged');
    } else {
      await refreshYoutubeProfile(id);
      emit('youtubeProfileChanged');
    }
    feedback.value = added
      ? '已添加到本地关注名单'
      : bilibili
        ? '已刷新 UP 主资料与本地头像'
        : '已刷新频道资料';
  } catch (e) {
    profileError.value = {
      id,
      message:
        (added ? '已添加关注，' : '') +
        (bilibili ? 'UP 主资料获取失败：' : '频道资料获取失败：') +
        e +
        '。请点击「刷新」重试。',
    };
  } finally {
    refreshing.value = undefined;
  }
}

async function save() {
  if (busy.value || (!current.value && !preview.value)) return;
  formError.value = '';
  busy.value = true;
  try {
    const account = current.value;
    let added: number | undefined;
    if (!account) {
      const youtube = preview.value?.platform === 'youtube';
      added = await follow(
        url.value,
        name.value,
        notes.value,
        youtube ? youtubeEnabled.value : undefined,
        preview.value?.platform === 'bilibili' ? bilibiliEnabled.value : undefined,
      );
      if (preview.value?.platform === 'bilibili') {
        emit('bilibiliProfileChanged');
        feedback.value = '已添加到本地关注名单，并获取 UP 主资料';
      }
      if (youtube) await refreshProfile(added, true);
      platform.value =
        preview.value?.platform === 'bilibili' ? 'bilibili' : youtube ? 'youtube' : 'all';
      status.value = query.value = '';
    } else if (action.value === 'remove') {
      await unfollow(account.id);
      if (account.platform === 'youtube') feedback.value = '已取消关注，已归档素材保留';
      if (account.platform === 'bilibili') feedback.value = '已取消关注，已归档素材与选集占位保留';
    } else {
      const youtube = account.platform === 'youtube';
      const nickname = youtube ? name.value.trim() || account.handle : name.value;
      await editFollow(account.id, nickname, notes.value);
      if (youtube || account.platform === 'bilibili') {
        platform.value = account.platform;
        status.value = query.value = '';
        feedback.value = '已更新关注信息';
      }
    }
    editor.value?.close();
    await reload();
    if (added !== undefined) {
      await nextTick();
      rosterEl.value
        ?.querySelector(`[data-account="${added}"]`)
        ?.scrollIntoView({ block: 'nearest' });
    }
  } catch (e) {
    formError.value = String(e);
  } finally {
    busy.value = false;
  }
}

async function perform(account: Follow, operation: 'open' | 'toggle' | 'refresh') {
  if (busy.value) return;
  busy.value = true;
  error.value = feedback.value = '';
  try {
    if (operation === 'open') {
      if (account.platform === 'bilibili') await openBilibiliChannel(account.handle);
      else await openProfile(account.id);
    } else if (operation === 'refresh') {
      await refreshProfile(account.id);
      await reload();
    } else {
      await setCollectionEnabled(account.id, !account.enabled);
      if (account.platform === 'bilibili')
        feedback.value = account.enabled
          ? '仅暂停定时采集，仍可手动采集'
          : '已启用定时采集，将在下一计划时间执行';
      if (account.platform === 'youtube') {
        feedback.value = account.enabled
          ? '仅暂停定时采集，仍可手动采集'
          : youtubePlan.value?.enabled === false
            ? '频道已启用，YouTube 总开关仍关闭'
            : youtubePlan.value?.enabled
              ? '已启用，将在下一计划时间采集'
              : '频道定时采集已启用，不会立即发起任务';
      }
      await reload();
    }
  } catch (e) {
    error.value = String(e);
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <main class="follows" :class="{ 'bilibili-follows': platform === 'bilibili' }">
    <header>关注管理<small>/ 本地关注名单</small><span class="push"></span></header>
    <div class="bar">
      <div class="tabs">
        <button
          v-for="tab in tabs"
          :key="tab"
          type="button"
          class="tab"
          :class="{ on: platform === tab }"
          :aria-pressed="platform === tab"
          @click="platform = tab"
        >
          {{ labels[tab] }} {{ count(tab) }}
        </button>
      </div>
      <input
        id="roster-search"
        v-model="query"
        class="push"
        type="search"
        aria-label="搜索关注名单"
        :placeholder="
          platform === 'bilibili' || platform === 'all'
            ? '搜索昵称、账号 / UID、备注'
            : '搜索昵称、@账号、备注'
        "
      />
      <SelectBox v-model="status" label="采集状态" :options="statusOptions" align="right" />
      <button type="button" class="primary" :disabled="busy || loading" @click="showForm('add')">
        ＋ 添加关注
      </button>
    </div>
    <div v-if="platform === 'youtube' || platform === 'all'" class="hint">
      {{
        `YouTube · ${youtubeScheduleSummary(youtubePlan)}　${enabledChannels} 个频道已启用。暂停只影响定时采集。`
      }}<button type="button" class="link" @click="emit('openYoutubeSettings')">采集配置</button>
    </div>
    <div v-if="platform === 'bilibili' || platform === 'all'" class="hint">
      B 站 · {{ bilibiliScheduleSummary(bilibiliPlan) }}　{{ enabledBilibili }} 个 UP
      主已启用。暂停只影响定时采集。<button
        type="button"
        class="link"
        @click="emit('openBilibiliSettings')"
      >
        采集配置
      </button>
    </div>
    <div v-if="error" role="alert" class="hint danger">
      {{ error }} <button type="button" @click="reload">重试</button>
    </div>
    <div ref="rosterEl" class="scroll">
      <table class="roster">
        <thead>
          <tr>
            <th class="platform">平台</th>
            <th>作者 / 主页</th>
            <th class="notes">备注</th>
            <th class="status">
              {{ platform === 'youtube' || platform === 'bilibili' ? '定时采集' : '采集状态' }}
            </th>
            <th class="actions">操作</th>
          </tr>
        </thead>
        <tbody id="accounts">
          <tr v-for="a in visible" :key="a.id" :data-account="a.id">
            <td class="platform">{{ labels[a.platform] }}</td>
            <td>
              <button
                type="button"
                class="link"
                style="text-align: left; white-space: normal"
                :title="`打开主页：${a.url}`"
                :disabled="busy"
                @click="perform(a, 'open')"
              >
                <span class="name">{{ a.name }}</span><small
                  >{{ a.platform === 'bilibili' ? `UID ${a.handle}` : `@${a.handle}` }} ↗</small
                >
              </button>
              <div v-if="profileError?.id === a.id" role="alert" class="danger">
                {{ profileError.message }}
              </div>
            </td>
            <td class="notes muted" :title="a.notes">{{ a.notes || '—' }}</td>
            <td class="nowrap">
              <span class="live" :class="a.enabled ? 'ok' : 'muted'">{{ state(a) }}</span>
            </td>
            <td class="actions">
              <div class="buttons">
                <template v-if="a.platform === 'x'">
                  <button type="button" :disabled="busy" @click="emit('view', a.handle)">
                    文章
                  </button>
                  <button
                    v-if="a.enabled"
                    type="button"
                    :disabled="busy"
                    @click="emit('collect', a.handle)"
                  >
                    采集
                  </button>
                </template>
                <template v-else-if="a.platform === 'youtube'">
                  <button type="button" :disabled="busy" @click="emit('openYoutubeVideos', a.id)">
                    视频
                  </button>
                  <button type="button" :disabled="busy" @click="emit('collectYoutube', a.id)">
                    采集
                  </button>
                </template>
                <template v-else-if="a.platform === 'bilibili'">
                  <button type="button" :disabled="busy" @click="emit('openBilibiliVideos', a.id)">
                    视频
                  </button>
                  <button type="button" :disabled="busy" @click="emit('collectBilibili', a.id)">
                    采集
                  </button>
                </template>
                <button
                  type="button"
                  :disabled="busy"
                  :aria-label="
                    a.platform === 'youtube'
                      ? `${a.enabled ? '暂停' : '启用'} ${a.name} 的定时采集`
                      : undefined
                  "
                  @click="perform(a, 'toggle')"
                >
                  {{ a.enabled ? '暂停' : a.platform !== 'x' ? '启用' : '恢复' }}
                </button>
                <button
                  v-if="a.platform !== 'x'"
                  type="button"
                  :disabled="busy"
                  @click="perform(a, 'refresh')"
                >
                  {{ refreshing === a.id ? '刷新中' : '刷新' }}
                </button>
                <button type="button" :disabled="busy" @click="showForm('edit', a)">编辑</button>
                <button type="button" :disabled="busy" @click="showForm('remove', a)">
                  取消关注
                </button>
              </div>
            </td>
          </tr>
          <tr v-if="!visible.length && !error">
            <td colspan="5" class="empty">
              <span role="status">{{ loading ? '正在加载…' : '没有匹配的关注账号' }}</span>
            </td>
          </tr>
        </tbody>
      </table>
    </div>
    <footer>
      <span id="roster-total">共 {{ visible.length }} 个账号</span>
      <span class="push">仅管理本地关注名单</span>
    </footer>
    <div class="toast" role="status">{{ feedback }}</div>
    <dialog
      ref="editor"
      class="editor"
      aria-labelledby="edit-title"
      @cancel="busy && $event.preventDefault()"
    >
      <form @submit.prevent="save">
        <h2 id="edit-title">
          {{ action === 'add' ? '添加关注' : action === 'edit' ? '编辑关注' : '取消关注' }}
        </h2>
        <template v-if="action === 'remove'">
          <p v-if="current?.platform === 'bilibili'">
            将「{{ current.name }}」移出本地关注名单？已归档素材、选集占位、收藏和采集进度均保留。
          </p>
          <p v-else-if="current?.platform === 'youtube'">
            将「{{ current.name }}」移出本地关注名单？已归档素材、收藏和采集进度均保留。
          </p>
          <template v-else>
            <p v-if="current">
              {{ labels[current.platform] }} · {{ current.name }} @{{ current.handle }}
            </p>
            <p>从本地关注名单移除该账号？已采集的文章、收藏和同步进度会保留。</p>
          </template>
        </template>
        <template v-else>
          <p v-if="current?.platform === 'bilibili'">B 站 · {{ current.name }}</p>
          <p v-else-if="current?.platform === 'youtube'">YouTube · @{{ current.handle }}</p>
          <p v-else-if="current">
            {{ labels[current.platform] }} · {{ current.name }} @{{ current.handle }}
          </p>
          <template v-else>
            <label class="field"
              >主页链接<input
                id="profile"
                v-model.trim="url"
                name="url"
                type="url"
                required
                :placeholder="
                  platform === 'bilibili' || platform === 'all'
                    ? 'https://space.bilibili.com/UID 或 YouTube / X 主页'
                    : platform === 'youtube'
                      ? 'https://www.youtube.com/@频道'
                      : 'https://x.com/账号 或 https://www.youtube.com/@频道'
                "
              />
            </label>
            <small v-if="previewLoading" role="status">正在获取 UP 主昵称…</small>
            <small
              v-else-if="preview"
              id="preview"
              :class="{ ok: preview.platform === 'bilibili' }"
              role="status"
              >{{
                preview.platform === 'bilibili'
                  ? 'B 站 · ' + bilibiliPreview?.name
                  : labels[preview.platform] + ' · @' + preview.handle
              }}</small
            >
            <small v-else-if="parseError" class="danger" role="alert"
              >{{ parseError }}
              <button type="button" class="link" @click="previewRevision++">重试</button></small
            >
          </template>
          <label class="field"
            >昵称<input
              v-model="name"
              name="name"
              maxlength="80"
              :required="current?.platform === 'x'"
              placeholder="留空使用账号名"
          /></label>
          <label class="field"
            >备注<textarea
              v-model="notes"
              name="notes"
              maxlength="500"
              :rows="current?.platform === 'x' ? 3 : 2"
            />
          </label>
          <p v-if="!current && preview?.platform === 'bilibili'">
            <label class="choice-line"
              ><input
                v-model="bilibiliEnabled"
                class="choice-control"
                name="bilibili-on"
                type="checkbox"
              />参与 B 站定时采集</label
            >
          </p>
          <p v-if="!current && preview?.platform === 'youtube'">
            <label class="choice-line"
              ><input
                v-model="youtubeEnabled"
                class="choice-control"
                name="on"
                type="checkbox"
              />参与 YouTube 定时采集</label
            >
          </p>
        </template>
        <div class="error" role="alert">{{ formError }}</div>
        <div class="row end">
          <button type="button" :disabled="busy" @click="editor?.close()">取消</button>
          <button
            type="submit"
            :class="action === 'remove' ? 'danger' : 'primary'"
            :disabled="busy || (!current && !preview)"
          >
            {{
              refreshing != null
                ? '正在获取频道资料…'
                : action === 'remove'
                  ? '确认取消关注'
                  : '保存'
            }}
          </button>
        </div>
      </form>
    </dialog>
  </main>
</template>
