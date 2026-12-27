<script setup lang="ts">
defineProps<{ enabled: boolean; label: string; disabled?: boolean }>();
defineEmits<{ toggle: [] }>();
</script>
<template>
  <button
    type="button"
    class="switch"
    role="switch"
    :disabled="disabled"
    :aria-label="label"
    :aria-checked="enabled"
    @click="$emit('toggle')"
  >
    <i aria-hidden="true"></i>{{ enabled ? '已开启' : '已关闭' }}
  </button>
</template>
<style scoped>
.switch {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 0;
  border: 0;
  color: var(--accent);
  background: transparent;
}
.switch i {
  width: 31px;
  height: 18px;
  border-radius: 10px;
  padding: 3px;
  background: #a4b1c1;
}
.switch i::before {
  content: '';
  display: block;
  width: 12px;
  height: 12px;
  border-radius: 50%;
  background: white;
}
.switch[aria-checked='true'] i {
  background: var(--accent);
}
.switch[aria-checked='true'] i::before {
  margin-left: auto;
}
.switch:disabled {
  cursor: not-allowed;
  opacity: 1;
}
.switch:disabled:not(.keep-state) {
  color: #a4b0bf;
}
.switch:disabled:not(.keep-state) i {
  background: #dce2eb;
}
</style>
