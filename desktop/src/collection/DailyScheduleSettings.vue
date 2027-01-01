<script lang="ts">
import type { Ref } from 'vue';
import type { Platform } from '../api/accounts';

export type ScheduleEditor = { platform: Platform; time: string; error: string };

export function guardScheduleEditor(editor: Ref<ScheduleEditor | undefined>) {
  if (!editor.value) return false;
  editor.value = { ...editor.value, error: '请先确认或取消正在编辑的时间。' };
  return true;
}
</script>

<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue';
import TimePicker from './TimePicker.vue';

const props = defineProps<{
  platform: Platform;
  disabled: boolean;
  switchDisabled?: boolean;
  timeLabel: string;
}>();
const plan = defineModel<{ enabled: boolean; times: string[] }>({ required: true });
const editor = defineModel<ScheduleEditor | undefined>('editor', { required: true });
const editing = computed(() =>
  editor.value?.platform === props.platform ? editor.value : undefined,
);
const hour = ref('');
const minute = ref('');
const hours = ref<InstanceType<typeof TimePicker>>();
const editorBox = ref<HTMLElement>();
const pad = (n: number) => String(n).padStart(2, '0');

watch(
  editing,
  current => {
    if (current?.error) editorBox.value?.scrollIntoView({ block: 'nearest' });
  },
  { flush: 'post' },
);

function finish() {
  editor.value = undefined;
}

function toggle() {
  if (editing.value && guardScheduleEditor(editor)) return;
  plan.value = { ...plan.value, enabled: !plan.value.enabled };
}

async function edit(time = '') {
  if (guardScheduleEditor(editor)) return;
  const soon = new Date(Date.now() + 5 * 60_000);
  hour.value = time ? time.slice(0, 2) : pad(soon.getHours());
  minute.value = time ? time.slice(3) : pad(soon.getMinutes());
  editor.value = { platform: props.platform, time, error: '' };
  await nextTick();
  editorBox.value?.scrollIntoView({ block: 'nearest' });
  hours.value?.focus();
}

function remove(time: string) {
  if (editing.value && guardScheduleEditor(editor)) return;
  plan.value = { ...plan.value, times: plan.value.times.filter(t => t !== time) };
}

function clearError() {
  if (editing.value?.error) editor.value = { ...editing.value, error: '' };
}

function confirm() {
  const current = editing.value;
  if (!current) return;
  const time = `${hour.value}:${minute.value}`;
  const times = plan.value.times.filter(t => t !== current.time);
  if (times.includes(time)) {
    editor.value = { ...current, error: `${time} 已在时间表里，请换一个时间。` };
    return;
  }
  plan.value = { ...plan.value, times: [...times, time].sort() };
  finish();
}
</script>

<template>
  <div class="setting-part">
    <div class="row">
      <h3 v-if="platform !== 'bilibili'">{{ timeLabel }}采集</h3>
      <button
        type="button"
        class="switch"
        :class="{ on: plan.enabled }"
        role="switch"
        :aria-label="`启用${platform === 'bilibili' ? ' B 站' : ''}${timeLabel}定时采集`"
        :aria-checked="plan.enabled"
        :disabled="disabled || switchDisabled"
        @click="toggle"
      ></button>
      <template v-if="platform === 'bilibili'"
        ><strong>定时采集</strong
        ><span class="muted">{{ plan.enabled ? '已开启' : '已关闭' }}</span></template
      >
      <small v-else>{{
        plan.enabled ? '每日 · 本机时间 · 24 小时制' : '已关闭 · 仍可手动采集'
      }}</small>
    </div>
    <div class="row" :style="platform === 'bilibili' ? { marginTop: '12px' } : undefined">
      <span v-if="platform === 'bilibili'" class="muted">普通视频</span>
      <span v-for="time in plan.times" :key="time" class="slot">
        <button
          type="button"
          :aria-label="`修改${platform === 'bilibili' ? ' B 站' : ''}${timeLabel}时间 ${time}`"
          :disabled="disabled"
          @click="edit(time)"
        >
          {{ time }}
        </button>
        <button
          type="button"
          :aria-label="`删除${platform === 'bilibili' ? ' B 站' : ''}${timeLabel}时间 ${time}`"
          :disabled="disabled"
          @click="remove(time)"
        >
          ×
        </button>
      </span>
      <button
        type="button"
        :aria-label="
          platform === 'bilibili'
            ? '添加 B 站普通视频时间'
            : platform === 'youtube'
              ? '添加普通视频时间'
              : undefined
        "
        :disabled="disabled"
        @click="edit()"
      >
        ＋ 添加时间
      </button>
    </div>
    <div :id="`editor-${platform}`">
      <div v-if="editing" id="time-editor" ref="editorBox" :inert="disabled">
        <div class="row" style="margin-top: 12px">
          {{ editing.time ? '修改执行时间' : '新增执行时间' }}
          <TimePicker ref="hours" v-model="hour" part="hour" @update:model-value="clearError" />
          :
          <TimePicker v-model="minute" part="minute" @update:model-value="clearError" />
          <button type="button" class="primary" @click="confirm">确定</button>
          <button type="button" @click="finish">取消编辑</button>
        </div>
        <p id="time-error" class="warn" :role="editing.error ? 'alert' : undefined">
          {{ editing.error }}
        </p>
      </div>
    </div>
    <p v-if="platform !== 'bilibili'" :class="{ warn: plan.enabled && !plan.times.length }">
      {{
        plan.enabled
          ? plan.times.length
            ? `每天执行 ${plan.times.length} 次。`
            : '请至少添加一个执行时间。'
          : '已保留时间表和采集进度。'
      }}
    </p>
    <slot />
  </div>
</template>
