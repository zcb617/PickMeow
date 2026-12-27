<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, useId } from 'vue';

export interface SelectOption {
  value: string;
  label: string;
}

const props = withDefaults(
  defineProps<{
    options: SelectOption[];
    label: string;
    disabled?: boolean;
    align?: 'left' | 'right';
  }>(),
  { disabled: false, align: 'left' },
);
const model = defineModel<string>({ required: true });

const id = useId();
const root = ref<HTMLElement>();
const trigger = ref<HTMLButtonElement>();
const list = ref<HTMLElement>();
const open = ref(false);
const active = ref(0);

const selectedIndex = computed(() => props.options.findIndex(o => o.value === model.value));
const currentLabel = computed(
  () => props.options[selectedIndex.value]?.label ?? props.options[0]?.label ?? model.value,
);

function scrollActive() {
  void nextTick(() => {
    list.value?.children[active.value]?.scrollIntoView({ block: 'nearest' });
  });
}

function openMenu() {
  if (props.disabled || !props.options.length) return;
  active.value = selectedIndex.value >= 0 ? selectedIndex.value : 0;
  open.value = true;
  scrollActive();
}

function closeMenu(focusTrigger = false) {
  open.value = false;
  if (focusTrigger) trigger.value?.focus({ preventScroll: true });
}

function toggle() {
  if (open.value) closeMenu();
  else openMenu();
}

function choose(index: number) {
  const option = props.options[index];
  if (option) model.value = option.value;
  closeMenu(true);
}

function onKey(event: KeyboardEvent) {
  if (event.isComposing || event.ctrlKey || event.metaKey || event.altKey) return;
  if (event.key === 'Escape' && open.value) {
    event.preventDefault();
    event.stopPropagation();
    closeMenu(true);
    return;
  }
  if (event.key === 'Tab' && open.value) {
    closeMenu();
    return;
  }
  if (event.key === 'Enter' || event.key === ' ') {
    event.preventDefault();
    event.stopPropagation();
    if (open.value) choose(active.value);
    else openMenu();
    return;
  }
  if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return;
  event.preventDefault();
  event.stopPropagation();
  const count = props.options.length;
  if (!count) return;
  if (!open.value) {
    openMenu();
    return;
  }
  if (event.key === 'Home') active.value = 0;
  else if (event.key === 'End') active.value = count - 1;
  else active.value = (active.value + (event.key === 'ArrowDown' ? 1 : -1) + count) % count;
  scrollActive();
}

function onOutside(event: Event) {
  if (open.value && !root.value?.contains(event.target as Node)) closeMenu();
}

onMounted(() => {
  document.addEventListener('pointerdown', onOutside, true);
  document.addEventListener('focusin', onOutside, true);
});
onUnmounted(() => {
  document.removeEventListener('pointerdown', onOutside, true);
  document.removeEventListener('focusin', onOutside, true);
});
</script>

<template>
  <div ref="root" class="select-box">
    <button
      ref="trigger"
      type="button"
      class="trigger"
      role="combobox"
      aria-haspopup="listbox"
      :aria-label="label"
      :aria-expanded="open"
      :aria-controls="id"
      :aria-activedescendant="open ? `${id}-${active}` : undefined"
      :title="currentLabel"
      :disabled="disabled"
      @click="toggle"
      @keydown="onKey"
    >
      <span class="label">{{ currentLabel }}</span>
    </button>
    <div
      v-if="open"
      :id="id"
      ref="list"
      class="menu"
      :class="{ right: align === 'right' }"
      role="listbox"
      :aria-label="label"
      @mousedown.prevent
    >
      <div
        v-for="(option, i) in options"
        :id="`${id}-${i}`"
        :key="option.value"
        class="option"
        :class="{ active: i === active, selected: option.value === model }"
        role="option"
        :aria-selected="option.value === model"
        :title="option.label"
        @mousemove="active = i"
        @click="choose(i)"
      >
        <span class="text">{{ option.label }}</span>
        <span v-if="option.value === model" class="check" aria-hidden="true">✓</span>
      </div>
    </div>
  </div>
</template>

<style scoped>
.select-box {
  position: relative;
  display: inline-flex;
  min-width: 0;
  color: var(--text);
}
.trigger {
  position: relative;
  display: inline-flex;
  align-items: center;
  width: 100%;
  height: 30px;
  padding: 0 26px 0 10px;
  text-align: left;
  background: white;
  border: 1px solid #cfd8e3;
  border-radius: 4px;
  color: var(--text);
}
.trigger:hover:not(:disabled) {
  background: #f5f8fc;
  border-color: #b7c6d8;
}
.trigger[aria-expanded='true'] {
  border-color: var(--accent);
  outline: 1px solid var(--accent);
  background: white;
}
.label {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.trigger::after {
  content: '';
  position: absolute;
  right: 10px;
  top: 50%;
  width: 6px;
  height: 6px;
  margin-top: -4px;
  border: solid var(--muted);
  border-width: 0 1.5px 1.5px 0;
  transform: rotate(45deg);
  pointer-events: none;
}
.trigger[aria-expanded='true']::after {
  margin-top: -1px;
  border-color: var(--accent);
  transform: rotate(225deg);
}
.menu {
  position: absolute;
  top: calc(100% + 4px);
  left: 0;
  z-index: 20;
  min-width: 100%;
  max-width: min(320px, 70vw);
  max-height: min(260px, 45vh);
  overflow-y: auto;
  overscroll-behavior: contain;
  padding: 4px;
  background: white;
  border: 1px solid var(--line);
  border-radius: 6px;
  box-shadow: 0 4px 14px #172c4520;
}
.menu.right {
  left: auto;
  right: 0;
}
.option {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 5px 8px;
  border-radius: 4px;
  font-size: 12px;
  line-height: 1.5;
  color: var(--text);
  cursor: pointer;
}
.text {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.option.active {
  background: var(--selected);
  color: var(--accent);
}
.option.selected {
  color: var(--accent);
  font-weight: 600;
}
.check {
  flex-shrink: 0;
  font-size: 11px;
  color: var(--accent);
}
</style>
