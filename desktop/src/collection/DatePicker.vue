<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, useId } from 'vue';

const day = defineModel<string>({ required: true });
const id = useId();
const picker = ref<HTMLElement>();
const trigger = ref<HTMLButtonElement>();
const open = ref(false);
const active = ref(new Date());
const today = ref('');
const weekdays = ['一', '二', '三', '四', '五', '六', '日'];
const pad = (n: number) => String(n).padStart(2, '0');
const key = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
const month = computed(() => `${active.value.getFullYear()} 年 ${active.value.getMonth() + 1} 月`);
const days = computed(() => {
  const y = active.value.getFullYear(),
    m = active.value.getMonth();
  const offset = (new Date(y, m, 1).getDay() + 6) % 7;
  return Array.from({ length: 42 }, (_, i) => {
    const date = new Date(y, m, 1 - offset + i, 12);
    return { value: key(date), label: date.getDate(), outside: date.getMonth() !== m };
  });
});

function focusDay() {
  nextTick(() =>
    picker.value
      ?.querySelector<HTMLButtonElement>('[tabindex="0"]')
      ?.focus({ preventScroll: true }),
  );
}
function toggle() {
  open.value = !open.value;
  if (!open.value) return;
  today.value = key(new Date());
  active.value = new Date(`${day.value || today.value}T12:00:00`);
  focusDay();
}
function close() {
  open.value = false;
  trigger.value?.focus({ preventScroll: true });
}
function choose(value: string) {
  day.value = value;
  close();
}
function turn(delta: number) {
  const d = active.value,
    y = d.getFullYear(),
    m = d.getMonth() + delta;
  const last = new Date(y, m + 1, 0).getDate();
  active.value = new Date(y, m, Math.min(d.getDate(), last), 12);
}
function navigate(event: KeyboardEvent) {
  const move: Record<string, number> = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -7, ArrowDown: 7 };
  if (event.key === 'PageUp' || event.key === 'PageDown') turn(event.key === 'PageUp' ? -1 : 1);
  else if (event.key in move) {
    const date = new Date(active.value);
    date.setDate(date.getDate() + move[event.key]);
    active.value = date;
  } else return;
  event.preventDefault();
  focusDay();
}
function outside(event: Event) {
  if (open.value && !picker.value?.contains(event.target as Node)) open.value = false;
}
onMounted(() => {
  document.addEventListener('pointerdown', outside, true);
  document.addEventListener('focusin', outside, true);
});
onUnmounted(() => {
  document.removeEventListener('pointerdown', outside, true);
  document.removeEventListener('focusin', outside, true);
});
</script>

<template>
  <div ref="picker" class="picker" @keydown.esc.stop.prevent="close">
    <button
      ref="trigger"
      class="trigger"
      type="button"
      :aria-expanded="open"
      :aria-controls="id"
      aria-haspopup="dialog"
      :aria-label="day ? `执行日期：${day}` : '执行日期'"
      @click="toggle"
    >
      <svg viewBox="0 0 24 24" aria-hidden="true">
        <rect x="3" y="5" width="18" height="16" rx="2" />
        <path d="M7 3v4m10-4v4M3 10h18" />
      </svg>
      {{ day || '执行日期' }}
    </button>
    <div v-if="open" :id="id" class="calendar" role="dialog" aria-label="选择执行日期">
      <div class="months">
        <button aria-label="上个月" @click="turn(-1)">‹</button>
        <strong aria-live="polite">{{ month }}</strong>
        <button aria-label="下个月" @click="turn(1)">›</button>
      </div>
      <div class="days" @keydown="navigate">
        <span v-for="name in weekdays" :key="name">{{ name }}</span>
        <button
          v-for="d in days"
          :key="d.value"
          :aria-label="d.value"
          :aria-pressed="d.value === day"
          :aria-current="d.value === today ? 'date' : undefined"
          :tabindex="d.value === key(active) ? 0 : -1"
          :class="{ outside: d.outside }"
          @click="choose(d.value)"
        >
          {{ d.label }}
        </button>
      </div>
      <div class="actions">
        <button @click="choose('')">清除日期</button><button @click="choose(today)">今天</button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.picker {
  position: relative;
  color: var(--text);
  font-variant-numeric: tabular-nums;
}
.trigger {
  display: flex;
  align-items: center;
  gap: 8px;
  height: 30px;
  min-width: 132px;
}
.trigger svg {
  width: 15px;
  stroke: var(--muted);
}
.trigger[aria-expanded='true'],
button:focus-visible {
  outline: 1px solid var(--accent);
}
.calendar {
  position: absolute;
  z-index: 3;
  top: calc(100% + 5px);
  left: 0;
  padding: 10px;
  background: white;
  border: 1px solid var(--line);
  border-radius: 6px;
  box-shadow: 0 4px 14px #172c4520;
}
.calendar button {
  border: 0;
  padding: 0;
  height: 28px;
}
.calendar button:hover {
  color: var(--accent);
  background: var(--selected);
}
.months,
.actions {
  display: flex;
  align-items: center;
  justify-content: space-between;
}
.months button {
  width: 32px;
  font: 20px/1 sans-serif;
}
.months strong {
  font-size: 13px;
}
.days {
  display: grid;
  grid-template-columns: repeat(7, 32px);
  gap: 2px;
  text-align: center;
}
.days span {
  line-height: 28px;
  color: var(--muted);
}
.outside {
  color: #97a5b7;
}
.days button[aria-current='date'] {
  color: var(--accent);
  box-shadow: inset 0 0 0 1px var(--accent);
}
.days button[aria-pressed='true'] {
  color: white;
  background: var(--accent);
}
.actions {
  border-top: 1px solid var(--line);
  padding-top: 6px;
  margin-top: 8px;
}
.actions button {
  color: var(--accent);
  padding: 0 8px;
}
</style>
