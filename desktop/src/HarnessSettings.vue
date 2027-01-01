<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import {
  harnessStatus,
  removeHarness,
  syncAllHarnesses,
  syncHarness,
  type ApiServiceStateDto,
  type HarnessItemDto,
  type HarnessOverviewDto,
  type HarnessStatus,
} from './api/service';
const props = defineProps<{ active: boolean; dirty: boolean; saved: ApiServiceStateDto }>();
const emit = defineEmits<{ syncing: [boolean]; overview: [HarnessOverviewDto | undefined] }>();
const overview = ref<HarnessOverviewDto>();
const busy = ref(false);
const notice = ref('');
const error = ref('');
const labels: Record<HarnessStatus, string> = {
  not_installed: '未检测到',
  not_configured: '未配置',
  outdated: '需更新',
  synced: '已同步',
  error: '异常',
};
const blocked = computed(() => busy.value || props.dirty || !overview.value?.ready);
const canSyncAll = computed(
  () =>
    !blocked.value &&
    overview.value?.items.some(i => i.status === 'not_configured' || i.status === 'outdated'),
);
function detail(item: HarnessItemDto) {
  if (item.error) return item.error;
  if (item.reasons.length) return item.reasons.join(' · ');
  if (item.status === 'not_installed') return '未找到目录或可执行文件';
  return `MCP ${item.mcpSynced ? '✓' : '—'} · Skill ${item.skillSynced ? '✓' : '—'}`;
}
let scan = 0;
async function refresh() {
  const id = ++scan;
  error.value = '';
  notice.value = '';
  busy.value = true;
  try {
    const result = await harnessStatus();
    if (scan === id) overview.value = result;
  } catch (e) {
    if (scan === id) {
      overview.value = undefined;
      error.value = String(e);
    }
  } finally {
    if (scan === id) busy.value = false;
  }
}
watch(overview, value => emit('overview', value), { deep: true });
defineExpose({ refresh });
// The parent loads saved state at startup, on navigation and after every successful save.
watch(
  () => props.saved,
  () => void refresh(),
  { immediate: true },
);
async function apply(item?: HarnessItemDto, remove = false) {
  if (!overview.value || busy.value || (!remove && blocked.value)) return;
  busy.value = true;
  emit('syncing', true);
  error.value = '';
  notice.value = '';
  const id = ++scan;
  try {
    if (item) {
      const next = await (remove ? removeHarness(item.kind) : syncHarness(item.kind));
      if (scan !== id) return;
      overview.value.items = overview.value.items.map(row => (row.kind === next.kind ? next : row));
      if (next.error) error.value = next.error;
      else notice.value = `${item.name} ${remove ? '已移除' : '已同步'}，请重新加载客户端。`;
    } else {
      const result = await syncAllHarnesses();
      if (scan !== id) return;
      overview.value.items = result.items;
      notice.value = `已同步 ${result.updated} 个客户端${result.failed ? `，${result.failed} 个异常，请检查下方提示` : ''}。请重新加载客户端。`;
    }
  } catch (e) {
    if (scan === id) {
      await refresh();
      error.value = String(e);
    }
  } finally {
    if (scan === id) busy.value = false;
    emit('syncing', false);
  }
}
</script>
<template>
  <div class="harness">
    <div class="heading">
      <h2>代理接入</h2>
      <span>MCP: social-workspace · Skill: social-library</span>
      <button :disabled="busy" @click="refresh">重新检测</button
      ><button class="primary" :disabled="!canSyncAll" @click="apply()">一键同步全部</button>
    </div>
    <p>仅为本机客户端写入上述 MCP 与 Skill，改写前自动备份。配置和备份可能含令牌，请勿分享。</p>
    <p v-if="dirty" class="hint">上方配置有未保存修改，请先保存后再同步代理。</p>
    <p v-else-if="overview && !overview.ready" class="hint">
      请先在上方填写并保存至少 16 位访问 Token 后，再执行自动配置。
    </p>
    <p v-if="overview && !overview.serviceRunning">
      {{
        saved.status === 'failed'
          ? '接口服务启动失败，请先检查上方配置。'
          : '接口服务尚未开启，开启后代理即可连通。'
      }}
    </p>
    <p v-if="error || notice || busy" role="status" :class="{ hint: error }">
      {{ busy ? '正在处理…' : error || notice }}
    </p>
    <div v-for="item in overview?.items" :key="item.kind" class="client" :data-harness="item.kind">
      <div class="identity">
        <strong>{{ item.name }}</strong><small :title="item.mcpPath">{{ item.mcpPath }}</small>
      </div>
      <div class="status">
        <span :class="item.status">{{ labels[item.status] }}</span><small :title="item.skillPath">{{
          detail(item)
        }}</small>
      </div>
      <div class="actions">
        <button v-if="item.status === 'not_installed'" disabled>未安装</button>
        <button
          v-else-if="item.status === 'error'"
          :disabled="busy"
          :aria-label="`重新检测 ${item.name}`"
          @click="refresh"
        >
          重新检测
        </button>
        <template v-else>
          <button :disabled="blocked" :aria-label="`同步 ${item.name}`" @click="apply(item)">
            {{
              item.status === 'synced'
                ? '重新同步'
                : item.status === 'outdated'
                  ? '更新配置'
                  : '一键配置'
            }}
          </button>
          <button
            v-if="item.status !== 'not_configured'"
            :aria-label="`移除 ${item.name}`"
            :disabled="busy"
            @click="apply(item, true)"
          >
            移除
          </button>
        </template>
      </div>
    </div>
  </div>
</template>
<style scoped>
.harness {
  font-size: 12px;
  color: var(--muted);
}
.heading,
.status,
.actions {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}
.heading span {
  margin-right: auto;
}
h2 {
  font-size: 15px;
  color: var(--text);
  margin: 0;
}
p {
  margin: 6px 0;
}
.hint,
.outdated,
.error {
  color: #92530b;
  background: #fff2d8;
}
.hint {
  padding: 6px 10px;
  border-radius: 5px;
}
.client {
  display: grid;
  align-items: center;
  grid-template-columns: minmax(0, 1.15fr) minmax(0, 1fr) 144px;
  gap: 12px;
  border-top: 1px solid var(--line);
  padding: 10px 0;
}
p + .client {
  margin-top: 12px;
}
.identity strong {
  font-size: 13px;
  color: var(--text);
}
small {
  font-size: 12px;
  margin: 0;
  padding: 0;
  background: none;
}
.identity small {
  display: block;
  overflow-wrap: anywhere;
  font-size: 11px;
}
.status span {
  border-radius: 14px;
  padding: 2px 9px;
  white-space: nowrap;
}
.status small {
  min-width: 80px;
  flex: 1;
  overflow-wrap: anywhere;
}
.synced {
  background: #e4f6ed;
  color: #156844;
}
.not_configured {
  background: #edf1f6;
}
.not_installed {
  background: #f5f6f8;
  color: #788495;
}
.actions {
  justify-content: flex-end;
}
button:disabled {
  cursor: not-allowed;
}
@media (max-width: 940px) {
  .heading span {
    order: 1;
    width: 100%;
  }
  h2 {
    margin-right: auto;
  }
  .client {
    grid-template-columns: minmax(0, 1fr) 144px;
    gap: 4px;
  }
  .actions {
    grid-area: 1 / 2 / 3 / 3;
  }
  .status {
    grid-column: 1;
  }
}
</style>
