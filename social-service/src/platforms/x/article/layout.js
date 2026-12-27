// 移植自 claw_info/x_capture.py 的 LAYOUT，仅用于单篇文章。
(scope, expected, videoSlots=[], format) => {
 if (!scope || scope.url!==expected.url || !scope.bodyEl || scope.body!==expected.body ||
     location.origin!=='https://x.com' || location.pathname.toLowerCase()!==new URL(scope.url).pathname.toLowerCase()) return null;
 const {bodyEl,strippedTitle='',media,quotes,ads=[],pictures=[]}=scope;
 const titlePrefix=strippedTitle.replace(/\s/g,'');
 const imageMap=new Map(pictures.map(p=>[p.e,p.url]));
 const visible=e=>e && e.isConnected && e.checkVisibility({opacityProperty:true,visibilityProperty:true}) &&
   e.getBoundingClientRect().height>0;
 if (!visible(bodyEl) || [...document.querySelectorAll('[role=dialog],[data-testid=sheetDialog],iframe[src*="captcha" i]')].some(visible)) return null;
 const excluded='[data-testid=quoteTweet],[data-testid=User-Name],article[data-testid=tweet],input,textarea,[role=dialog],[role=menu],iframe';
 const controls=[...bodyEl.querySelectorAll('button')].filter(e=>!e.querySelector('video') && !pictures.some(p=>e.contains(p.e)));
 const ignore=[...quotes,...ads,...controls,...bodyEl.querySelectorAll(excluded)];
 const slots=ads.filter(e=>bodyEl.contains(e) && !e.parentElement.closest('[data-testid=placementTracking]'));
 const blocked=e=>ignore.some(q=>q.contains(e));
 const parts=[], errors=[], chunks=[];
 let text='';
 function flush(end) {
   const t=text.replace(/[ \t]+\n/g,'\n').replace(/\n{3,}/g,'\n\n').trim();
   const block = t ? {type:'text',text:t} : null;
   if (block) parts.push(block);
   chunks.push({block,end});
   text='';
 }
 function asset(e,kind) {
   flush(e);
   const refs=videoMap.get(e);
   if (refs) {
     for (const videoSlot of refs) parts.push({type:'video',videoSlot});
     return;
   }
   const block={type:kind,url:''};
   if (kind==='image') {
     try {
       const u=new URL(imageMap.get(e));
       if (u.protocol==='https:' && u.host==='pbs.twimg.com' && /^\/(media|card_img)\//.test(u.pathname) &&
           !u.username && !u.password && ![...u.searchParams.keys()].some(k=>!['format','name','tag'].includes(k))) block.url=u.href;
     } catch {}
   } else {
     const v=e.matches('video')?e:e.querySelector('video');
     const download=e.closest('a[download]') || e.querySelector('a[download]');
     const raw=download?.href||v?.currentSrc||v?.src||v?.querySelector('source')?.src||'';
     try {
       const u=new URL(raw);
       if (u.protocol==='https:' && u.host==='video.twimg.com' && !u.username && !u.password &&
           ![...u.searchParams.keys()].some(k=>!['format','name','tag'].includes(k)) &&
           (download||v?.controls) && !v?.mediaKeys && !v?.srcObject &&
           !v?.controlsList?.contains('nodownload') && /\.(mp4|webm)$/i.test(u.pathname)) block.url=u.href;
     } catch {}
   }
   parts.push(block);
 }
 // 按正文里的位置插入媒体。沿用作者原段落，避开图片放大按钮及播放器的控件文字。
 const selector='video,[data-testid=videoPlayer],[data-testid=videoComponent]';
 const mediaNodes=[...imageMap.keys(),...bodyEl.querySelectorAll(selector),...media];
 const inDocumentOrder=(a,b)=>a.compareDocumentPosition(b)&Node.DOCUMENT_POSITION_FOLLOWING?-1:1;
 const players=[...new Set(mediaNodes.map(e=>e.closest('[data-testid=videoComponent]')||
   e.closest('[data-testid=videoPlayer]')||e))].sort(inDocumentOrder);
 const isVideoNode=e=>e.matches(selector) || /video_thumb/.test(imageMap.get(e)||'');
 // Draft.js identifies the videos; mounted players locate them among ordinary photos.
 const videoMap=new Map(), anchored=[];
 const hints=new Map(videoSlots.map(([key,count])=>[key+'-0-0',{key,count}]));
 const located=new Set();
 for (const offset of bodyEl.querySelectorAll('[data-offset-key]')) {
   const hint=hints.get(offset.dataset.offsetKey);
   if (!hint || located.has(hint.key)) continue;
   const atomic=offset.closest('[data-block=true]');
   const node=atomic && atomic!==bodyEl && bodyEl.contains(atomic) ? atomic : offset;
   if (!visible(node) || blocked(node)) continue;
   located.add(hint.key);
   anchored.push(node);
   const candidates=players.filter(e=>node.contains(e) && isVideoNode(e) && visible(e) && !blocked(e));
   const mounted=candidates.filter(e=>e.matches(selector));
   const positioned=mounted.length===hint.count ? mounted : candidates;
   // If X hasn't mounted all players, keep the verified videos at their atomic block.
   for (let i=0;i<hint.count;i++) {
     const anchor=positioned.length===hint.count ? positioned[i] : node;
     const refs=videoMap.get(anchor)||[];
     refs.push([hint.key,i]);
     videoMap.set(anchor,refs);
   }
 }
 const elements=[...videoMap.keys(),...players.filter(e=>!videoMap.has(e) && (!isVideoNode(e) ||
   !anchored.some(node=>node.contains(e) || e.contains(node))))];
 elements.sort(inDocumentOrder);
 const body=expected.body, compact=body.replace(/\s/g,'');
 let pos=0,n=0;
 for (const e of elements) {
   if (!visible(e) || blocked(e)) continue;
   const image=imageMap.has(e) && !e.matches(selector), url=imageMap.get(e)||'';
   let offset=0;
   if (bodyEl.contains(e)) {
     const range=document.createRange();
     range.setStart(bodyEl,0);
     let prefix='';
     for (const slot of slots) {
       if (!(slot.compareDocumentPosition(e)&Node.DOCUMENT_POSITION_FOLLOWING)) continue;
       range.setEndBefore(slot);
       prefix+=range.toString();
       range.setStartAfter(slot);
     }
     range.setEndBefore(e);
     prefix=(prefix+range.toString()).replace(/\s/g,'');
     if (titlePrefix && prefix.startsWith(titlePrefix)) prefix=prefix.slice(titlePrefix.length);
     offset=prefix.length;
     if (!compact.startsWith(prefix)) {
       const tail=prefix.slice(-32), idx=compact.indexOf(tail);
       if (tail.length>=8 && idx>=0 && idx===compact.lastIndexOf(tail)) offset=idx+tail.length;
       else {errors.push('图片或视频对应段落待核');offset=n}
     }
   } else if (e.compareDocumentPosition(bodyEl)&Node.DOCUMENT_POSITION_PRECEDING) offset=compact.length;
   const start=pos;
   while (pos<body.length && n<offset) {if(!/\s/.test(body[pos])) n++;pos++}
   text=body.slice(start,pos);
   asset(e,image&&!/video_thumb/.test(url)?'image':'video');
 }
 text=body.slice(pos);
 flush();
 if (format && !errors.length) format(scope, chunks);
 return {parts,errors};
}
