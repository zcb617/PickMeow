// 只给既有图文块补排版，不从网页复制 HTML，也不改变正文和媒体序号。
({bodyEl, strippedHeading}, chunks) => {
  const blocks = selector => [...bodyEl.querySelectorAll(selector)].filter(el =>
    el !== strippedHeading && !el.parentElement.closest(selector) &&
    !el.closest('[data-testid=placementTracking]') && !el.querySelector('[data-testid=placementTracking]') &&
    el.checkVisibility({visibilityProperty:true}));
  let nodes = blocks('[data-block=true]');
  if (!nodes.length) nodes = blocks('h1,h2,h3,h4,p,li,blockquote,pre,hr,table');
  const compact = text => text.replace(/\s/g, '');
  const words = lines => compact(lines.flatMap(line => line.runs.map(run => run.text)).join(''));
  function link(a) {
    if (!a || !/^https?:$/.test(a.protocol) || a.username || a.password) return;
    return a.href;
  }
  function inline(el, text) {
    const runs = [];
    function visit(node, style) {
      if (node.nodeType === Node.TEXT_NODE || node.nodeName === 'BR') {
        runs.push({text: node.nodeName === 'BR' ? '\n' : node.data, ...style});
        return;
      }
      if (!(node instanceof HTMLElement) || node.hidden || node.style.display === 'none') return;
      const next = {...style};
      if (node.matches('b,strong') || /^(bold|[6-9]00)$/.test(node.style.fontWeight)) next.bold = true;
      if (node.matches('i,em') || node.style.fontStyle === 'italic') next.italic = true;
      if (node.matches('s,del,strike') || node.style.textDecorationLine.includes('line-through')) next.strike = true;
      if (node.matches('code')) next.code = true;
      if (node.matches('a[href]')) next.link = link(node);
      for (const child of node.childNodes) visit(child, next);
    }
    visit(el, {});
    if (runs.map(r => r.text).join('') === text) return runs;
    // 相邻的块级标签之间可以没有文本节点。按可见原文补齐空白，不能把两个词连成一个。
    const aligned = [];
    let end = 0;
    for (const run of runs) {
      const word = run.text.trim();
      if (!word) continue;
      let start = end;
      while (start < text.length && /\s/.test(text[start])) start++;
      if (!text.startsWith(word, start)) return [{text}];
      if (start > end) aligned.push({text:text.slice(end, start)});
      aligned.push({...run, text:word});
      end = start + word.length;
    }
    if (text.slice(end).trim()) return [{text}];
    if (end < text.length) aligned.push({text:text.slice(end)});
    return aligned;
  }
  function read(el) {
    const text = el.innerText;
    if (!text.trim()) {
      return el.matches('hr') || el.querySelector('hr,[role=separator]') ? [{kind:'divider', runs:[]}] : [];
    }
    const plain = [{kind:'paragraph', runs:[{text}]}];
    if (el.querySelector('[data-testid=tweet],[data-testid=quoteTweet]')) return plain;
    const table = el.matches('table') ? el : el.querySelector('table');
    if (table) {
      const rows = [...table.rows].map(row => ({
        kind: row.querySelector('th') ? 'tableHeader' : 'tableRow',
        runs: [...row.cells].map(cell => {
          const text = cell.innerText;
          const a = cell.querySelector('a[href]');
          return a && a.innerText === text ? {text, link: link(a)} : {text};
        }),
      }));
      return words(rows) === compact(text) ? rows : plain;
    }
    const pre = el.matches('pre') ? el : el.querySelector('pre');
    if (pre) {
      // 有语言名时让它留在代码框外，复制代码不会把标题一起带走。
      const code = pre.innerText;
      if (!code || !text.trimEnd().endsWith(code.trimEnd())) return plain;
      const label = text.trimEnd().slice(0, -code.trimEnd().length).trim();
      return [...(label ? [{kind:'paragraph', runs:[{text:label,code:true}]}] : []),
        {kind:'code', runs:[{text:code}]}];
    }
    if (el.matches('section')) return plain;
    const kind = el.matches('li') ? (el.parentElement.matches('ol') ? 'ordered' : 'unordered') :
      ({H1:'heading1', H2:'heading2', H3:'heading3', H4:'heading3', BLOCKQUOTE:'quote'})[el.tagName] || 'paragraph';
    return [{kind, runs: inline(el, text)}];
  }
  // 每个媒体位置界定一个区间。即使一段有未知控件，也不能把格式错套到下一张图后面的同名段落。
  let at = 0;
  for (const {block, end} of chunks) {
    const first = at;
    while (at < nodes.length && (!end || nodes[at].contains(end) ||
      (nodes[at].compareDocumentPosition(end) & Node.DOCUMENT_POSITION_FOLLOWING))) at++;
    if (!block || first === at) continue;
    try {
      const lines = nodes.slice(first, at).flatMap(read);
      if (words(lines) === compact(block.text)) block.format = lines;
    } catch {
      // 嵌入控件结构异常时仍保留本块纯文本，继续读取后面的段落。
    }
  }
}
