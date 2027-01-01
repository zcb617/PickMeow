// 移植自 claw_info/x_long.py 的 DOM，仅用于单篇文章。
({handle, detail, scope, metricsOnly, allowEmptyBody}) => {
 const main=document.querySelector('main [data-testid=primaryColumn]');
 const rows=[], result={rows,y:Math.round(window.scrollY)};
 const visible=e=>e && e.checkVisibility() && e.getBoundingClientRect().height>0;
 const shown=e=>visible(e) && e.getBoundingClientRect().bottom>0 && e.getBoundingClientRect().top<innerHeight;
 const alerts=[...document.querySelectorAll('[role=alert],[data-testid=error-detail],[data-testid=emptyState]')]
   .filter(shown).map(e=>e.innerText).join(' ');
 result.blocked=/rate limit|too many requests|请求过多|次数限制|超过频率|利用制限|verify you are human|验证你是人类|log in to continue|登录后继续/i.test(alerts);
 if (!main || result.blocked) return result;
 const post='article[data-testid=tweet]', user='[data-testid=User-Name]';
 const placement='[data-testid=placementTracking]';
 // X 会在正常文章的段落之间插入广告。只在广告所在分支拆开取字，其余段落沿用原排版。
 function withoutAds(e) {
   if (e.nodeType===Node.TEXT_NODE) return e.data;
   if (e.nodeType!==Node.ELEMENT_NODE || e.matches(placement) ||
       (!e.checkVisibility() && getComputedStyle(e).display!=='contents')) return '';
   if (!e.querySelector(placement)) return e.innerText || '';
   return [...e.childNodes].map(withoutAds).filter(Boolean).join('\n');
 }
 const read='[data-testid=twitterArticleReadView],[data-testid=twitter-article-read-view]';
 const title='[data-testid=twitter-article-title],[data-testid=twitterArticleTitle]';
 const roots=[...main.querySelectorAll(post+','+read)].filter(e=>!e.parentElement.closest(post+','+read));
 for (const node of roots) {
   if (!shown(node) || node.closest('[data-testid=quoteTweet]')) continue;
   // 部分详情页把作者、标题和互动放在阅读区的同级节点，限定在这一条作品容器内。
   const a=detail && node.matches(read) ? (node.closest('[data-testid=cellInnerDiv]') || node) : node;
   const ads=[...a.querySelectorAll(placement)];
   if (a.closest(placement) ||
       withoutAds(a).split('\n').some(t=>/^(Ad|广告|廣告|Promoted|プロモーション)$/.test(t.trim()))) continue;
   const primary=[...a.querySelectorAll(user)].find(e=>!e.closest(placement));
   const quotes=[...a.querySelectorAll('[data-testid=quoteTweet],[role=link],'+post)]
      .filter(e=>e.matches('[data-testid=quoteTweet],'+post) || (e.querySelector(user) && !e.contains(primary)));
   const all=s=>[...a.querySelectorAll(s)].filter(e=>visible(e) && !e.closest(placement) && !quotes.some(q=>q.contains(e)));
   const first=s=>all(s)[0];
   const article=a.matches(read)?a:first(read);
   const heading=first(title) || article?.querySelector('h1');
   const rich=first('[data-testid=twitterArticleRichTextView],[data-testid=twitter-article-body],.public-DraftEditor-content,[data-contents=true]');
   const outside=s=>all(s).filter(e=>!rich?.contains(e));
   // 正文懒加载的引用推文也可能带锁或转帖标记，只检查原帖元信息。
   if (outside('[data-testid=icon-lock],[aria-label*="Protected" i],[aria-label*="受保护"],[aria-label*="非公開"],[data-testid=socialContext]').length) continue;
   const profile='/'+handle.toLowerCase();
   const author=outside(user)[0] || (detail && article && outside('a[href]').find(e=>e.pathname.toLowerCase()===profile));
   const profiles=author?[author,...author.querySelectorAll('a[href]')].filter(e=>e.pathname):[];
   const same=profiles.some(e=>e.origin==='https://x.com' && e.pathname.toLowerCase()===profile) ||
      (detail && article && !profiles.length && author?.innerText.toLowerCase().split(/\s+/).includes('@'+handle.toLowerCase()));
   const clock=outside('time').find(t=>t.closest('a[href*="/status/"]'));
   const link=clock?.closest('a') || outside('a[href*="/status/"]').find(e=>/^\/\w+\/status\/\d+$/.test(e.pathname));
   const path=link?.pathname || (detail && article && location.origin==='https://x.com' ? location.pathname : '');
   const m=path.match(/^\/([a-zA-Z0-9_]{1,15})\/status\/(\d+)$/);
   if (!m || !same || (link && link.origin!=='https://x.com') || m[1].toLowerCase()!==handle.toLowerCase()) continue;
   const url='https://x.com/'+handle+'/status/'+m[2];
   const published=(clock || outside('time')[0])?.dateTime || null;
   if (url.toLowerCase()!==detail.toLowerCase()) continue;
   if (!rich && !article && outside('a[href$="/superfollows/subscribe"]').some(e=>
       e.origin==='https://x.com' && e.pathname.toLowerCase()===profile+'/superfollows/subscribe')) {
     return {...result,paywall:true};
   }
   if (!(article || (heading && (rich || allowEmptyBody)))) continue;
   const bodyEl=rich || (article!==a ? article : null);
   if (metricsOnly) return {rows:[{url, metrics:readMetrics().metrics}]};
   let body=bodyEl ? withoutAds(bodyEl).trim() : '';
   // 只剥离正文容器内的标题；作者在正文重复的外部标题须原样保留。
   const strippedTitle=heading && bodyEl?.contains(heading) && body.startsWith(heading.innerText) ? heading.innerText : '';
   if (strippedTitle) body=body.slice(strippedTitle.length).trim();
   // 可点图片有时用背景绘制，透明 img 仅负责布局。按同一画面位置去重，保留文中再次出现的图。
   const pictures=[];
   const candidates=new Set(all('img,[style*="background" i],[role=img],[data-testid=tweetPhoto]'));
   const allowedImage=/^https:\/\/pbs\.twimg\.com\/(?:media|card_img|amplify_video_thumb|ext_tw_video_thumb)\//;
   for (const e of candidates) {
     if (author.contains(e) || e.closest('[data-testid=UserAvatar],nav,aside,[role=dialog],[role=menu]') ||
         e.closest(placement) || quotes.some(q=>q.contains(e))) continue;
     if (!e.checkVisibility({opacityProperty:true,visibilityProperty:true})) {
       if (e.matches('img') && allowedImage.test(e.currentSrc||e.src)) {
         // 透明占位图的实际画面可能由父层或兄弟节点绘制。
         candidates.add(e.parentElement);
         for (const other of e.parentElement.children) candidates.add(other);
       }
       continue;
     }
     const bg=getComputedStyle(e).backgroundImage.match(/^url\(["']?([^"')]+)["']?\)$/)?.[1];
     const src=e.matches('img')?(e.currentSrc||e.src):bg;
     if (!allowedImage.test(src)) continue;
     const r=e.getBoundingClientRect();
     if (!r.width || pictures.some(p=>p.url===src && (p.e.contains(e) ||
        (Math.abs(p.top-r.top)<2 && Math.abs(p.left-r.left)<2)))) continue;
     pictures.push({e,url:src,top:r.top,left:r.left});
   }
   // X 按可见区挂载图片。保留之前滚动时见到的地址，未加载的媒体也必须留在原段落。
   const mediaPath=profile+'/article/'+m[2]+'/media/';
   const cache=globalThis.articleMedia ??= new Map();
   for (const anchor of all('a[href*="/media/"]')) {
     if (anchor.origin!=='https://x.com' || !anchor.pathname.toLowerCase().startsWith(mediaPath) ||
         anchor.querySelector('video,[data-testid=videoPlayer],[data-testid=videoComponent]')) continue;
     const matches=pictures.filter(p=>anchor.contains(p.e));
     if (matches.length) {
       cache.set(anchor.pathname,matches[0].url);
       for (const p of matches) pictures.splice(pictures.indexOf(p),1);
     }
     // X wraps photo carousels in <nav>. Only trust a photo inside a
     // verified media link of this article, never arbitrary navigation icons.
     if (!matches.length && bodyEl?.contains(anchor) && anchor.closest('nav') &&
         /^\d+$/.test(anchor.pathname.slice(mediaPath.length)) &&
         !anchor.closest('aside,[role=dialog],[role=menu]')) {
       const urls=new Set([...anchor.querySelectorAll('img')].map(e=>e.currentSrc||e.src)
         .filter(src=>/^https:\/\/pbs\.twimg\.com\/media\//.test(src)));
       if (urls.size===1) cache.set(anchor.pathname,[...urls][0]);
     }
     pictures.push({e:anchor,url:cache.get(anchor.pathname)||''});
   }
   const cover=pictures.find(p=>(!rich || !rich.contains(p.e)) &&
       (p.e.closest('[data-testid=article-cover-image]') ||
        (bodyEl && !bodyEl.contains(p.e) &&
          (p.e.compareDocumentPosition(bodyEl)&Node.DOCUMENT_POSITION_FOLLOWING)) ||
        (!rich && heading && !heading.contains(p.e) &&
          (p.e.compareDocumentPosition(heading)&Node.DOCUMENT_POSITION_FOLLOWING))) &&
       (!p.url || /^https:\/\/pbs\.twimg\.com\/(media|card_img)\//.test(p.url)));
   if (cover) pictures.splice(pictures.indexOf(cover),1);
   if (scope && body && bodyEl) {
     const media=[...pictures.map(p=>p.e),...all('video,[data-testid=videoPlayer]')]
        .filter(e=>!bodyEl.contains(e) && !author.contains(e));
     return {url,body,bodyEl,strippedTitle,strippedHeading:strippedTitle?heading:null,media,quotes,ads,pictures};
   }
   function readMetrics() {
     const metrics={};
     const group=outside('[role=group][aria-label]')[0];
     const description=group?.getAttribute('aria-label')||'';
     if (/\d/.test(description)) metrics['原始互动']=description;
     for (const [label,id] of Object.entries({'回复':'reply','转帖':'retweet','点赞':'like','收藏':'bookmark'})) {
       const v=outside(`[data-testid=${id}],[data-testid=un${id}]`)[0]?.innerText.trim();
       if (v && /\d/.test(v)) metrics[label]=v;
     }
     const analytics=outside('a[href$="/analytics"]').find(e=>e.pathname.toLowerCase()===path.toLowerCase()+'/analytics');
     const v=analytics?.innerText.trim();
     if (v && /^[\d,.]+\s*[kmb万萬亿億]?$/i.test(v)) metrics['浏览']=v;
     const format=/^([\d,.]+\s*(?:[kmb]|万|萬|亿|億)?)\s*(?:views?|次查看|次浏览|次瀏覽|次观看|件の表示|回表示)$/i;
     const labels=[...description.split(/,\s+/),analytics?.getAttribute('aria-label')||''];
     if (!metrics['浏览']) {
       for (const e of outside('span')) {
         if (bodyEl?.contains(e) || author.contains(e) || heading?.contains(e)) continue;
         const label=e.innerText.trim();
         labels.push(label);
         if (/^(views?|次查看|次浏览|次瀏覽|件の表示)$/i.test(label)) labels.push(e.parentElement.innerText.trim());
       }
     }
     for (const t of labels) {
       const n=t.match(format);
       if (n && !metrics['浏览']) metrics['浏览']=n[1].trim();
     }
     return {metrics,group};
   }
   const {metrics,group}=readMetrics();
   const avatar=outside('img').find(e=>e.src.startsWith('https://pbs.twimg.com/profile_images/'))?.src;
   const nickname=author.innerText.split('\n').map(s=>s.trim()).find(s=>s&&!s.startsWith('@'));
   const links=[...new Set(all('a[href]').filter(e=>bodyEl?.contains(e) && !e.pathname.toLowerCase().startsWith(mediaPath) && /^https?:$/.test(e.protocol) && !e.username && !e.password).map(e=>e.href))];
   const end=outside('[data-testid=reply]')[0] || group || bodyEl || heading || article;
   const bottom=Math.max(
     bodyEl ? bodyEl.getBoundingClientRect().bottom : 0,
     end ? end.getBoundingClientRect().bottom : 0,
   );
   const complete=(!!body || !!allowEmptyBody) && !!end && !first('[data-testid=tweet-text-show-more-link]') &&
     bottom<innerHeight+1; // 页面滚动取整，末尾允许不足一像素的误差。
   rows.push({url,published,title:heading?.innerText.trim()||'',body,metrics,complete,links,nickname,avatar,cover:cover?.url});
 }
 if (!metricsOnly && !rows.length && alerts) {
   result.deleted=/this post was deleted|was deleted by the post author|(?:此|该)(?:帖子|推文)已被删除|このポストは削除されました/i.test(alerts);
   if (!result.deleted) {
     result.unavailable=/this page doesn['’]t exist|that page doesn['’]t exist|post is unavailable|account suspended|(?:此|该)页面不存在|(?:此|该)(?:帖子|内容)不可用|账号已被冻结|このページは存在しません/i.test(alerts);
   }
 }
 return result;
}
