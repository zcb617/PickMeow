<script lang="ts">
import { defineComponent, h, onUnmounted, ref, type PropType, type VNode } from 'vue';
import type { Article } from '../api/library';

type Lines = NonNullable<Article['blocks'][number]['format']>;
type Run = Lines[number]['runs'][number];

// 只生成阅读器自己的标签，归档中的内容一律作为文字，不执行原网页 HTML。
export default defineComponent({
  props: { lines: { type: Array as PropType<Lines>, required: true } },
  setup(props) {
    const notice = ref<{ run: Run; message: string }>();
    let timer: ReturnType<typeof setTimeout>;
    onUnmounted(() => clearTimeout(timer));
    async function copy(run: Run) {
      if (!run.link) return;
      clearTimeout(timer);
      try {
        await navigator.clipboard.writeText(run.link);
        notice.value = { run, message: '链接已复制' };
        timer = setTimeout(() => {
          notice.value = undefined;
        }, 1800);
      } catch {
        notice.value = { run, message: run.link };
      }
    }
    function inline(run: Run) {
      let node: VNode | string = run.text;
      if (run.code) node = h('code', [node]);
      if (run.bold) node = h('strong', [node]);
      if (run.italic) node = h('em', [node]);
      if (run.strike) node = h('s', [node]);
      if (!run.link) return node;
      return h('span', [
        h(
          'button',
          { type: 'button', title: `点击复制链接：${run.link}`, onClick: () => copy(run) },
          [node],
        ),
        notice.value?.run === run ? h('span', { role: 'status' }, notice.value.message) : null,
      ]);
    }
    return () => {
      const body: VNode[] = [];
      const lines = props.lines;
      for (let i = 0; i < lines.length; i++) {
        const { kind, runs } = lines[i];
        if (kind === 'ordered' || kind === 'unordered') {
          const items = [h('li', runs.map(inline))];
          while (lines[i + 1]?.kind === kind) items.push(h('li', lines[++i].runs.map(inline)));
          body.push(h(kind === 'ordered' ? 'ol' : 'ul', items));
        } else if (kind === 'tableHeader' || kind === 'tableRow') {
          const rows = [lines[i]];
          while (lines[i + 1]?.kind === 'tableRow') rows.push(lines[++i]);
          const cells = rows.map(row =>
            h(
              'tr',
              row.runs.map(cell => h(row.kind === 'tableHeader' ? 'th' : 'td', [inline(cell)])),
            ),
          );
          body.push(h('div', { class: 'table-wrap' }, [h('table', [h('tbody', cells)])]));
        } else if (kind === 'code') {
          body.push(h('pre', [h('code', runs.map(r => r.text).join(''))]));
        } else if (kind === 'divider') {
          body.push(h('hr'));
        } else {
          const tag = {
            heading1: 'h2',
            heading2: 'h3',
            heading3: 'h4',
            quote: 'blockquote',
            paragraph: 'p',
          }[kind];
          body.push(h(tag, runs.map(inline)));
        }
      }
      return h('div', { class: 'article-text' }, body);
    };
  },
});
</script>

<style scoped>
.article-text {
  font-size: 15px;
  line-height: 1.85;
}
p,
ol,
ul,
blockquote,
pre,
.table-wrap {
  margin: 0.95em 0;
}
p,
li,
blockquote,
h2,
h3,
h4 {
  white-space: pre-wrap;
}
h2,
h3,
h4 {
  line-height: 1.5;
  margin: 1.5em 0 0.55em;
}
h2 {
  font-size: 1.25em;
}
h3 {
  font-size: 1.13em;
}
h4 {
  font-size: 1.03em;
}
ol,
ul {
  padding-left: 1.75em;
}
li + li {
  margin-top: 0.35em;
}
blockquote {
  padding: 0.45em 1em;
  border-left: 3px solid #a9bfd6;
  color: #445c75;
  background: #f6f8fb;
}
hr {
  border: 0;
  border-top: 1px solid var(--line);
  margin: 1.7em 0;
}
code {
  font: 0.92em/1.65 monospace;
  background: #f0f3f7;
  padding: 0.1em 0.25em;
  border-radius: 4px;
}
pre {
  background: #f4f6f9;
  padding: 0.9em 1em;
  border-radius: 6px;
  tab-size: 4;
}
pre code {
  background: transparent;
  padding: 0;
}
pre,
.table-wrap {
  overflow-x: auto;
}
table {
  table-layout: auto;
  font-size: 14px;
  border-collapse: collapse;
}
tr {
  cursor: auto;
}
.article-text :is(td, th) {
  position: static;
  width: auto;
  min-width: 5em;
  font-size: inherit;
  white-space: pre-wrap;
  text-align: left;
  vertical-align: top;
  border: 1px solid var(--line);
  padding: 0.45em 0.7em;
}
th {
  font-weight: bold;
  color: var(--text);
}
button {
  display: inline;
  border: none;
  padding: 0;
  background: transparent;
  font: inherit;
  color: var(--accent);
  text-decoration: underline;
  text-underline-offset: 3px;
  overflow-wrap: anywhere;
}
[role='status'] {
  margin-left: 0.4em;
  font-size: 13px;
  color: var(--muted);
  user-select: text;
}
</style>
