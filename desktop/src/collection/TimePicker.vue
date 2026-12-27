<script setup lang="ts">
import { nextTick, ref, useId } from 'vue';

const props = defineProps<{ part: 'hour' | 'minute' }>();
const value = defineModel<string>({ required: true });
const isHour = props.part === 'hour';
const label = isHour ? '小时' : '分钟';
const count = isHour ? 24 : 60;
const columns = isHour ? 6 : 10;
const options = Array.from({ length: count }, (_, n) => String(n).padStart(2, '0'));
const id = useId();
const trigger = ref<HTMLButtonElement>();
const menu = ref<HTMLElement>();
const expanded = ref(false);
const active = ref(0);

defineExpose({ focus: () => trigger.value?.focus() });

async function open() {
  trigger.value?.focus();
  active.value = Number(value.value);
  expanded.value = true;
  await nextTick();
  menu.value?.scrollIntoView({ block: 'nearest' });
}

function choose(index: number) {
  value.value = options[index];
  expanded.value = false;
}

function onKey(e: KeyboardEvent) {
  if (e.isComposing || e.ctrlKey || e.metaKey || e.altKey) return;
  if (e.key === 'Escape' && expanded.value) {
    e.preventDefault();
    expanded.value = false;
    return;
  }
  if (e.key === 'Enter' || e.key === ' ') {
    e.preventDefault();
    if (expanded.value) choose(active.value);
    else void open();
    return;
  }
  const current = expanded.value ? active.value : Number(value.value);
  let index: number;
  switch (e.key) {
    case 'Home':
      index = 0;
      break;
    case 'End':
      index = count - 1;
      break;
    case 'ArrowRight':
      index = current + 1;
      break;
    case 'ArrowLeft':
      index = current - 1;
      break;
    case 'ArrowDown':
      index = current + (expanded.value ? columns : 1);
      break;
    case 'ArrowUp':
      index = current - (expanded.value ? columns : 1);
      break;
    default:
      return;
  }
  e.preventDefault();
  index = Math.max(0, Math.min(count - 1, index));
  if (expanded.value) active.value = index;
  else choose(index);
}
</script>

<template>
  <div class="picker" :class="part">
    <button
      ref="trigger"
      type="button"
      role="combobox"
      :aria-label="label"
      :aria-expanded="expanded"
      :aria-controls="id"
      :aria-activedescendant="expanded ? `${id}-${active}` : undefined"
      @click="expanded ? (expanded = false) : open()"
      @keydown="onKey"
      @blur="expanded = false"
    >
      {{ value }}
    </button>
    <div v-if="expanded" ref="menu" class="menu" @mousedown.prevent>
      <div class="caption">选择{{ label }}</div>
      <div
        :id="id"
        role="listbox"
        :aria-label="label"
        :style="{ gridTemplateColumns: `repeat(${columns}, 34px)` }"
      >
        <div
          v-for="(option, i) in options"
          :id="`${id}-${i}`"
          :key="option"
          role="option"
          :aria-selected="value === option"
          :class="{ active: active === i }"
          @mousemove="active = i"
          @click="choose(i)"
        >
          {{ option }}
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.picker {
  position: relative;
  font-variant-numeric: tabular-nums;
  color: var(--text);
}
button {
  position: relative;
  padding: 5px 26px 5px 11px;
  min-width: 56px;
  font: inherit;
  text-align: left;
}
button::after {
  content: '';
  position: absolute;
  right: 11px;
  top: 11px;
  width: 6px;
  height: 6px;
  border: solid var(--muted);
  border-width: 0 1.5px 1.5px 0;
  transform: rotate(45deg);
}
button:focus-visible,
button[aria-expanded='true'] {
  outline: 1px solid var(--accent);
}
button[aria-expanded='true']::after {
  top: 14px;
  transform: rotate(225deg);
}
.menu {
  position: absolute;
  bottom: calc(100% + 5px);
  left: 0;
  z-index: 1;
  padding: 7px;
  background: white;
  border: 1px solid var(--line);
  border-radius: 5px;
  box-shadow: 0 4px 14px #172c4520;
}
.minute .menu {
  left: -84px;
}
.caption {
  color: var(--muted);
  font-size: 12px;
  padding: 0 5px 5px;
}
[role='listbox'] {
  display: grid;
  gap: 2px;
}
[role='option'] {
  cursor: pointer;
  line-height: 27px;
  border-radius: 3px;
  text-align: center;
}
.active {
  background: var(--selected);
  color: var(--accent);
}
[aria-selected='true'] {
  background: var(--accent);
  color: white;
}
</style>
