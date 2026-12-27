<script setup lang="ts">
import { nextTick, ref } from 'vue';
import type { SchedulePlan } from '../api/browser';
import TimePicker from './TimePicker.vue';
import SettingSwitch from '../SettingSwitch.vue';
import SelectBox from '../SelectBox.vue';

defineProps<{ disabled: boolean }>();
const plan = defineModel<SchedulePlan>({ required: true });
const emit = defineEmits<{ editing: [active: boolean] }>();
const units = [
  { value: 'minutes', label: '分钟' },
  { value: 'hours', label: '小时' },
];
const editing = ref<string>();
const hour = ref('');
const minute = ref('');
const hours = ref<InstanceType<typeof TimePicker>>();
const duplicate = ref(false);
const pad = (n: number) => String(n).padStart(2, '0');

function finish() {
  editing.value = undefined;
  duplicate.value = false;
  emit('editing', false);
}

function toggle() {
  plan.value = { ...plan.value, enabled: !plan.value.enabled };
}

function changePost(change: Partial<SchedulePlan['post']>) {
  plan.value = { ...plan.value, post: { ...plan.value.post, ...change } };
}

function changeInterval(event: Event) {
  const input = event.target as HTMLInputElement;
  changePost({ interval: input.valueAsNumber });
}

function changeUnit(unit: string) {
  if (unit === 'minutes' || unit === 'hours') changePost({ unit });
}

async function edit(time = '') {
  const soon = new Date(Date.now() + 5 * 60_000);
  hour.value = time ? time.slice(0, 2) : pad(soon.getHours());
  minute.value = time ? time.slice(3) : pad(soon.getMinutes());
  editing.value = time;
  duplicate.value = false;
  emit('editing', true);
  await nextTick();
  hours.value?.focus();
}

function remove(time: string) {
  plan.value = { ...plan.value, times: plan.value.times.filter(t => t !== time) };
  if (editing.value === time || editing.value === undefined) finish();
  duplicate.value = false;
}

function confirm() {
  const time = `${hour.value}:${minute.value}`;
  const times = plan.value.times.filter(t => t !== editing.value);
  if (times.includes(time)) {
    duplicate.value = true;
    return;
  }
  plan.value = { ...plan.value, times: [...times, time].sort() };
  finish();
}
</script>

<template>
  <fieldset :disabled="disabled">
    <div class="row">
      <h3>长文采集</h3>
      <SettingSwitch
        class="keep-state"
        label="启用长文采集"
        :enabled="plan.enabled"
        :disabled="!plan.scope.includes('Articles')"
        @toggle="toggle"
      />
      <small>每日 · 本机时间 · 24 小时制</small>
    </div>
    <div class="slots">
      <div
        v-for="time in plan.times"
        :key="time"
        class="slot"
        :class="{ selected: editing === time }"
      >
        <button type="button" :aria-label="`修改时间 ${time}`" @click="edit(time)">
          <svg viewBox="0 0 16 16" aria-hidden="true">
            <circle cx="8" cy="8" r="6.5" />
            <path d="M8 4v4l3 1.8" /></svg
          >{{ time }}
        </button>
        <button type="button" :aria-label="`删除时间 ${time}`" @click="remove(time)">×</button>
      </div>
      <button type="button" class="add" @click="edit()">＋ 添加时间</button>
    </div>
    <div v-if="editing !== undefined" class="editor">
      {{ editing ? '修改执行时间' : '新增执行时间' }}
      <TimePicker ref="hours" v-model="hour" part="hour" @update:model-value="duplicate = false" />
      :
      <TimePicker v-model="minute" part="minute" @update:model-value="duplicate = false" />
      <button type="button" class="primary" @click="confirm">确定</button>
      <button type="button" @click="finish">取消编辑</button>
    </div>
    <p v-if="duplicate" class="warn" role="alert">
      {{ hour }}:{{ minute }} 已在时间表里，请换一个时间。
    </p>
    <p v-if="plan.enabled && plan.scope.includes('Articles')" class="summary">
      {{ plan.times.length ? `每天执行 ${plan.times.length} 次。` : '请添加至少一个执行时间。' }}
    </p>
    <p>仅采集已启用的 X 作者。长文首次回溯 90 天，之后增量采集。</p>
  </fieldset>
  <fieldset :disabled="disabled">
    <div class="row">
      <h3>短文采集</h3>
      <SettingSwitch
        class="keep-state"
        label="启用短文采集"
        :enabled="plan.post.enabled"
        :disabled="!plan.scope.includes('post')"
        @toggle="changePost({ enabled: !plan.post.enabled })"
      />
      <div class="interval">
        每隔
        <input
          aria-label="短文采集间隔"
          type="number"
          min="1"
          step="1"
          max="4294967295"
          required
          :value="plan.post.interval"
          @input="changeInterval"
        />
        <SelectBox
          label="短文采集间隔单位"
          :options="units"
          :disabled="disabled"
          :model-value="plan.post.unit"
          @update:model-value="changeUnit"
        />
      </div>
    </div>
    <p>短文独立定时采集，使用同一批已启用的 X 作者。采集失败时，下轮从该作者上次成功的位置继续。</p>
  </fieldset>
</template>

<style scoped>
fieldset {
  border: 0;
  margin: 0;
  padding: 14px 0;
  min-width: 0;
}
fieldset + fieldset {
  border-top: 1px solid var(--line);
}
.row {
  flex-wrap: wrap;
}
.interval {
  margin-left: 16px;
}
.interval input {
  width: 76px;
  height: 30px;
  border: 1px solid #cfd8e3;
  border-radius: 4px;
  padding: 0 8px;
  font: inherit;
  text-align: center;
  color: var(--text);
}
.interval .select-box {
  width: 80px;
}
.row,
.interval,
.slots,
.slot,
.editor {
  display: flex;
  align-items: center;
  gap: 8px;
}
h3 {
  font-size: 14px;
  font-weight: 600;
  color: var(--text);
  margin: 0;
}
small,
p {
  font-size: 12px;
  color: var(--muted);
}
small {
  margin: 0 0 0 auto;
  padding: 0;
  background: none;
}
p {
  margin: 6px 0 0;
}
p.warn {
  color: #9b5317;
}
.summary {
  font-size: 13px;
  color: #2c4f73;
  margin-top: 9px;
}
.slots {
  flex-wrap: wrap;
  margin: 12px 0 9px;
}
.slot {
  gap: 0;
  border: 1px solid #b7c9df;
  border-radius: 5px;
}
.slot.selected {
  border-color: var(--accent);
}
.slot button {
  border: 0;
  padding: 4px 10px;
  line-height: 21px;
  font-variant-numeric: tabular-nums;
}
.slot button:first-child {
  display: flex;
  align-items: center;
  gap: 7px;
  color: var(--accent);
  font-size: 14px;
  font-weight: 600;
}
.slot button:last-child {
  color: var(--muted);
  font-size: 16px;
  border-left: 1px solid var(--line);
  border-radius: 0 4px 4px 0;
}
svg {
  width: 14px;
  stroke-width: 1.4;
}
.add {
  border: 1px dashed #97aec9;
  color: var(--accent);
  height: 31px;
}
.editor {
  color: var(--muted);
  margin: 9px 0;
}
</style>
