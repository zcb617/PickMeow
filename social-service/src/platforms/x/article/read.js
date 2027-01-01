// x_long.read_visible 的详情分支：一次只读取当前原帖，滚到末尾再校验图文顺序。
(entry, dom, layout, format) => {
  const visible = selector => [...document.querySelectorAll(selector)].some(e => e.checkVisibility() && e.getBoundingClientRect().height);
  if (visible('[data-testid=loginButton],[data-testid=LoginForm_Login_Button],[data-testid=OCF_CallToAction_Button],[data-testid=sheetDialog] input,iframe[src*="captcha" i],iframe[title*="challenge" i]') ||
      /^\/(login|account|i\/flow)\b/.test(location.pathname)) {
    return { blocked: true, error: '请先在所选浏览器完成 X 登录或验证，再手动继续' };
  }
  if (location.origin !== 'https://x.com' || location.pathname.replace(/\/$/,'').toLowerCase() !== new URL(entry.detail).pathname.toLowerCase()) {
    return { error: '页面跳转到了其他地址，未读取原帖，请检查链接后重试' };
  }
  const view = dom(entry);
  if (view.blocked) return { blocked: true, error: 'X 暂时限制访问，已入库的文章保留，请稍后继续采集' };
  if (!entry.metricsOnly && view.deleted) return { error: '原帖已删除，本次未入库，已有本地内容不受影响' };
  if (!entry.metricsOnly && view.unavailable) return { error: '原帖暂时无法查看，已有本地内容不受影响，请检查原帖链接和访问权限后重试' };
  if (view.paywall) return { paywall: true };
  const row = view.rows[0];
  if (entry.metricsOnly) return row || {waiting:true};
  if ((!row?.body && !entry.allowEmptyBody) || !row?.title || !row.published) return { waiting: true };
  if (!row.complete) {
    window.scrollBy(0, Math.floor(innerHeight * 0.8));
    return { y: view.y };
  }
  if (!row.body && entry.allowEmptyBody) {
    return { ...row, blocks: [] };
  }
  const scope = dom({ ...entry, scope: true });
  const result = layout(scope, row, entry.videoSlots, format);
  if (!result || result.errors.length) return { error: '这篇长文的图文排版较特殊，暂无法对齐图片或视频位置，为避免错乱本次未入库（不影响其他文章）' };
  return { ...row, blocks: result.parts };
}
