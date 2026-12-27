// 仅确认页面状态。文章与分页信息来自浏览器收到的专栏响应。
(handle) => {
  const visible = e => e && e.checkVisibility() && e.getBoundingClientRect().height > 0;
  const shown = e => visible(e) && e.getBoundingClientRect().bottom > 0 && e.getBoundingClientRect().top < innerHeight;
  const any = selector => [...document.querySelectorAll(selector)].some(visible);
  if (any('[data-testid=loginButton],[data-testid=LoginForm_Login_Button],[data-testid=OCF_CallToAction_Button],[data-testid=sheetDialog] input,iframe[src*="captcha" i],iframe[title*="challenge" i]') || /^\/(login|account|i\/flow)\b/.test(location.pathname)) {
    return { blocked: true, error: '请在所选浏览器完成 X 登录或验证后继续' };
  }
  const profile = '/' + handle.toLowerCase();
  const expected = profile + '/articles';
  if (location.origin !== 'https://x.com' || location.pathname.toLowerCase().replace(/\/$/, '') !== expected) {
    return { error: '页面跳转到了其他地址，未打开作者的「文章」专栏，请检查作者主页后重试' };
  }
  const alerts = [...document.querySelectorAll('[role=alert],[data-testid=error-detail],[data-testid=emptyState]')]
    .filter(shown).map(e => e.innerText).join(' ');
  if (/rate limit|too many requests|请求过多|次数限制|超过频率|利用制限|verify you are human|验证你是人类|log in to continue|登录后继续/i.test(alerts)) {
    return { blocked: true, error: 'X 暂时限制访问，已停止读取专栏，已入库的文章保留，请稍后继续采集' };
  }
  const main = document.querySelector('main [data-testid=primaryColumn]');
  const selected = main && [...main.querySelectorAll('[role=tab][aria-selected=true]')].some(t => visible(t) &&
    (t.closest('a')?.pathname || t.querySelector('a')?.pathname || '').toLowerCase() === expected);
  if (!selected) return { waiting: true };
  const emptyState = main.querySelector('[data-testid=emptyState]');
  const empty = !!shown(emptyState) && /no articles|hasn.t (posted|written|published).*article|暂无文章|没有文章|還沒有文章|記事はありません/i.test(emptyState.innerText);
  if (main.querySelector('[data-testid=error-detail]') || (shown(emptyState) && !empty) ||
      [...main.querySelectorAll('[role=alert]')].some(e => shown(e) && e.innerText.trim())) {
    return { error: 'X 专栏页面加载失败，请检查浏览器后重试' };
  }
  return { empty, loading: !!main.querySelector('[role=progressbar]') };
}
