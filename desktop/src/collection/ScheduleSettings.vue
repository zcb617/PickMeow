<script setup lang="ts">
import { computed } from 'vue';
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

function changeInterval(event: Event) {
  const input = event.target as HTMLInputElement;
  changePost({ interval: input.valueAsNumber });
}

function changeUnit(event: Event) {
  const { value } = event.target as HTMLSelectElement;
  if (value === 'minutes' || value === 'hours') changePost({ unit: value });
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
      每隔
      <input
        name="post-interval"
        aria-label="短文采集间隔"
        type="number"
        min="1"
        step="1"
        max="4294967295"
        required
        style="width: 76px"
        :disabled="disabled"
        :value="plan.post.interval"
        @input="changeInterval"
      />
      <select
        aria-label="短文时间单位"
        :disabled="disabled"
        :value="plan.post.unit"
        @change="changeUnit"
      >
        <option value="minutes">分钟</option>
        <option value="hours">小时</option>
      </select>
    </div>
    <p>短文独立定时采集，使用同一批已启用的 X 作者。采集失败时，下轮从该作者上次成功的位置继续。</p>
  </div>
</template>
