<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import type { SearchHit } from '../api/library';
import { articleMetrics as metrics, formatArticleMetric, type ArticleSort } from './articleView';
import FavoriteButton from './FavoriteButton.vue';
import HighlightedText from './HighlightedText.vue';
import SearchSnippet from './SearchSnippet.vue';
import ShortPostPreview from './ShortPostPreview.vue';
import type { LibraryRow } from './shortPostView';
import { useXVirtualTable } from './useXVirtualTable';

const props = defineProps<{
  rows: LibraryRow[];
  short: boolean;
  active: boolean;
  full: boolean;
  width: number;
  currentId?: string;
  order: { sort: ArticleSort; descending: boolean };
  status: string;
  matches: Map<string, SearchHit> | null;
  saving: Set<string>;
  searching: boolean;
  searchError: string;
}>();
const emit = defineEmits<{
  select: [id: string, expand?: boolean];
  sort: [sort: ArticleSort];
  favorite: [row: LibraryRow];
  reset: [];
}>();
const grid = ref<HTMLElement>();
const head = ref<HTMLTableSectionElement>();
const columnCount = 3 + Object.keys(metrics).length;
const rowKey = (id: string) => `${props.short ? 'post' : 'article'}:${id}`;
const virtual = useXVirtualTable(
  grid,
  head,
  () => props.active,
  () => (props.currentId === undefined ? undefined : rowKey(props.currentId)),
);

function estimate(row: LibraryRow) {
  if ('post' in row) {
    const { content, quotes } = row.post;
    const text = content.text ? Math.min(5, Math.ceil(content.text.length / 40)) * 21 : 0;
    const media = Math.ceil(Math.min(content.media.length, 4) / 2) * 42;
    return Math.max(35, 13 + text + media + (quotes.length ? 60 : 0));
  }
  return 35 + (props.matches?.get(row.id)?.snippet ? 22 : 0);
}
watch(
  [() => props.rows, () => props.short, () => props.matches],
  ([rows], previous) =>
    virtual.replace(
      rows.map(row => rowKey(row.id)),
      index => estimate(rows[index]),
      previous?.[2] === props.matches,
    ),
  { immediate: true },
);
const rendered = computed(() =>
  virtual.slots.value.map(slot =>
    slot.type === 'space' ? slot : { ...slot, row: props.rows[slot.index] },
  ),
);

let appliedBasis: string | undefined;
function applyWidth(percent: number) {
  const basis = props.full ? '' : `calc(${percent}% - 4.5px)`;
  if (!grid.value || appliedBasis === basis) return false;
  grid.value.style.flexBasis = basis;
  appliedBasis = basis;
  return true;
}
watch([grid, () => props.width, () => props.full], () => applyWidth(props.width), {
  flush: 'post',
});

defineExpose({
  beginResize: virtual.beginResize,
  moveResize(percent: number) {
    if (applyWidth(percent)) virtual.resize(false);
  },
  endResize(percent: number) {
    virtual.resize(true, applyWidth(percent));
  },
  resetScroll: virtual.resetScroll,
  reveal: (id: string) => virtual.reveal(rowKey(id)),
});
</script>

<template>
  <section
    v-show="active"
    ref="grid"
    class="grid x-source-grid"
    :class="{ full, 'short-grid': short }"
    :aria-label="short ? '推文列表' : '文章列表'"
    @scroll.passive="virtual.onScroll"
  >
    <table :aria-rowcount="rows.length + 1">
      <thead ref="head">
        <tr aria-rowindex="1">
          <th>
            {{ short ? '推文' : '文章标题'
            }}<span
              v-if="!short && matches"
              title="作者和账号优先，其次是标题、摘录、正文；同级按所选列排序"
            >
              · 相关度优先</span
            >
          </th>
          <th class="author">作者</th>
          <th class="date">
            <button @click="emit('sort', 'published')">
              发布时间{{ order.sort === 'published' ? (order.descending ? ' ↓' : ' ↑') : '' }}
            </button>
          </th>
          <th v-for="(label, key) in metrics" :key="key" :class="key">
            <button @click="emit('sort', key)">
              {{ label }}{{ order.sort === key ? (order.descending ? ' ↓' : ' ↑') : '' }}
            </button>
          </th>
        </tr>
      </thead>
      <tbody>
        <template v-for="slot in rendered" :key="slot.key">
          <tr v-if="slot.type === 'space'" class="virtual-space" aria-hidden="true">
            <td :colspan="columnCount" :style="{ height: slot.height + 'px' }" />
          </tr>
          <tr
            v-else
            :ref="element => virtual.rowRef(slot.key, element)"
            :aria-rowindex="slot.index + 2"
            :class="{ selected: slot.row.id === currentId }"
            @click="emit('select', slot.row.id)"
            @dblclick="emit('select', slot.row.id, true)"
          >
            <td v-if="'post' in slot.row">
              <div class="short-post-cell">
                <FavoriteButton
                  :saved="slot.row.favorite"
                  :busy="saving.has(slot.key)"
                  :description="`${slot.row.author} 的短文`"
                  @toggle="emit('favorite', slot.row)"
                />
                <ShortPostPreview :post="slot.row.post" />
              </div>
            </td>
            <td v-else :title="slot.row.title">
              <FavoriteButton
                :saved="slot.row.favorite"
                :busy="saving.has(slot.key)"
                @toggle="emit('favorite', slot.row)"
              />
              <span v-if="slot.row.missing" class="warn" :title="`缺 ${slot.row.missing} 项媒体`"
                >●
              </span>
              <small v-else-if="status === 'missing'">已补齐</small>
              <small v-if="slot.row.state !== 'full'">{{
                slot.row.state === 'excerpt' ? '仅摘录' : '未核实'
              }}</small>
              <HighlightedText :text="slot.row.title" :spans="matches?.get(slot.row.id)?.title" />
              <SearchSnippet v-if="matches" :snippet="matches.get(slot.row.id)?.snippet" />
            </td>
            <td :title="slot.row.handle">
              <HighlightedText
                :text="slot.row.author"
                :spans="short ? undefined : matches?.get(slot.row.id)?.author"
              />
            </td>
            <td :title="slot.row.published ?? '时间未知'">
              {{ slot.row.published?.slice(5, 16).replace('T', ' ') ?? '未知' }}
            </td>
            <td v-for="(_, key) in metrics" :key="key" :class="key">
              {{ formatArticleMetric(slot.row[key]) }}
            </td>
          </tr>
        </template>
      </tbody>
    </table>
    <p v-if="!rows.length && !searching" class="no-result">
      {{ searchError || (short ? '没有符合条件的推文。' : '没有符合条件的文章。') }}
      <button @click="emit('reset')">清空筛选</button>
    </p>
  </section>
</template>

<style scoped>
.x-source-grid {
  overflow-anchor: none;
}
.short-post-cell {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr);
  align-items: start;
  gap: 5px;
}
.x-source-grid .virtual-space > td:first-child {
  border: 0;
  padding: 0;
}
.virtual-space {
  pointer-events: none;
}
</style>
