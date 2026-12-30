<script setup lang="ts">
import { computed } from 'vue';
import SelectBox from '../SelectBox.vue';
import type { SchedulePlan } from '../api/browser';
import DailyScheduleSettings, { type ScheduleEditor } from './DailyScheduleSettings.vue';

defineProps<{ disabled: boolean }>();
const plan = defineModel<SchedulePlan>({ required: true });
const editor = defineModel<ScheduleEditor | undefined>('editor', { required: true });
const daily = computed({
  get: () => ({ enabled: plan.value.enabled, times: plan.value.times }),
  set: value => (plan.value = { ...plan.value, ...value }),
});

function changePost(change: Partial<SchedulePlan['post']>) {
  plan.value = { ...plan.value, post: { ...plan.value.post, ...change } };
}

const units = [
  { value: 'minutes', label: '分钟' },
  { value: 'hours', label: '小时' },
];
const collectors = [
  { value: 'fxembed', label: 'FxEmbed' },
  { value: 'xbrowser', label: 'XBrowser' },
];

function changeNumber(field: 'interval' | 'batchSize', event: Event) {
  changePost({ [field]: (event.target as HTMLInputElement).valueAsNumber });
}

function changeUnit(value: string) {
  if (value === 'minutes' || value === 'hours') changePost({ unit: value });
}

function changeCollector(value: string) {
  if (value === 'fxembed' || value === 'xbrowser') changePost({ collector: value });
}
</script>

<template>
  <DailyScheduleSettings
    id="daily-x"
    v-model="daily"
    v-model:editor="editor"
    platform="x"
    time-label="长文"
    :disabled="disabled"
    :switch-disabled="!plan.scope.includes('Articles')"
  >
    <p>仅采集已启用的 X 作者。长文首次回溯 90 天，之后增量采集。</p>
  </DailyScheduleSettings>
  <div class="setting-part">
    <div class="row">
      <h3>短文采集</h3>
      <span id="short-toggle">
        <button
          type="button"
          class="switch"
          :class="{ on: plan.post.enabled }"
          role="switch"
          aria-label="启用短文定时采集"
          :aria-checked="plan.post.enabled"
          :disabled="disabled || !plan.scope.includes('post')"
          @click="changePost({ enabled: !plan.post.enabled })"
        ></button>
      </span>
      <div class="post-option">
        <span>每隔</span>
        <input
          name="post-interval"
          aria-label="短文采集间隔"
          type="number"
          min="1"
          step="1"
          max="4294967295"
          required
          :disabled="disabled"
          :value="plan.post.interval"
          @input="changeNumber('interval', $event)"
        />
        <SelectBox
          class="unit-select"
          label="短文时间单位"
          :options="units"
          :disabled="disabled"
          :model-value="plan.post.unit"
          @update:model-value="changeUnit"
        />
      </div>
      <div class="post-option">
        <label for="post-batch-size">每次采集人数</label>
        <input
          id="post-batch-size"
          name="post-batch-size"
          type="number"
          min="1"
          step="1"
          max="4294967295"
          required
          :disabled="disabled"
          :value="plan.post.batchSize"
          @input="changeNumber('batchSize', $event)"
        />
      </div>
      <div class="post-option">
        <span>采集器</span>
        <SelectBox
          class="collector-select"
          label="采集器"
          :options="collectors"
          :disabled="disabled"
          :model-value="plan.post.collector"
          @update:model-value="changeCollector"
        />
      </div>
    </div>
    <p>用于按作者采集；XBrowser 需要所选浏览器已登录 X，采集时会打开独立窗口。</p>
    <p>
      短文定时分批轮转，只采集已启用的 X 作者。采集失败不推进进度，下次轮到该作者时从原位置继续。
    </p>
  </div>
</template>

<style scoped>
.post-option {
  display: flex;
  align-items: center;
  gap: 8px;
}
.post-option input {
  width: 76px;
  height: 30px;
}
.unit-select {
  width: 82px;
}
.collector-select {
  width: 104px;
}
</style>
