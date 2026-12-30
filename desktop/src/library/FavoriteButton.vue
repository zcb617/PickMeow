<script setup lang="ts">
defineProps<{
  saved: boolean;
  busy: boolean;
  label?: boolean;
  description?: string;
  inFavorites?: boolean;
}>();
defineEmits<{ toggle: [] }>();
</script>

<template>
  <button
    v-if="inFavorites"
    type="button"
    :class="label ? 'push' : ['star', { on: saved }]"
    :aria-pressed="saved"
    :disabled="busy"
    :title="saved ? '取消个人收藏' : '加入个人收藏'"
    :aria-label="
      (saved ? '取消个人收藏' : '加入个人收藏') + (description ? `：${description}` : '')
    "
    @click.stop="$emit('toggle')"
    @dblclick.stop
  >
    {{ saved ? (label ? '★ 已收藏' : '★') : label ? '☆ 收藏' : '☆' }}
  </button>
  <button
    v-else
    class="star library-star"
    :class="{ labeled: label }"
    :aria-pressed="saved"
    :disabled="busy"
    :title="saved ? '取消个人收藏' : '加入个人收藏'"
    :aria-label="
      (saved ? '取消个人收藏' : '加入个人收藏') + (description ? `：${description}` : '')
    "
    @click.stop="$emit('toggle')"
    @dblclick.stop
  >
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path
        d="m12 3 2.85 5.77 6.36.93-4.6 4.48 1.08 6.33L12 17.52l-5.69 2.99 1.08-6.33-4.6-4.48 6.36-.93Z"
      />
    </svg>
    <template v-if="label">{{ saved ? '已收藏' : '收藏' }}</template>
  </button>
</template>

<style scoped>
.library-star {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 4px;
  vertical-align: middle;
  padding: 3px;
  background: transparent;
  border: 0;
  color: #7a899c;
}
.library-star svg {
  width: 16px;
  height: 16px;
  stroke-linejoin: round;
}
.library-star.labeled {
  padding: 4px 8px;
  border: 1px solid var(--line);
  color: var(--text);
}
.library-star:hover {
  background: #e8edf4;
}
.library-star[aria-pressed='true'] {
  color: #976116;
}
.library-star[aria-pressed='true'] svg {
  fill: #c68725;
}
</style>
