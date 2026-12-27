// 单篇文章的图片下载；视频不经浏览器传输。
async ({url,maxBytes})=>{
 const u=new URL(url);
 if (u.username || u.password || u.protocol!=='https:') return {};
 if (u.host!=='pbs.twimg.com' || !/^\/(media|card_img|profile_images)\//.test(u.pathname)) return {};
 const controller=new AbortController();
 const timer=setTimeout(()=>controller.abort(),20000);
 try {
   const r=await fetch(url,{credentials:'omit',redirect:'error',referrerPolicy:'no-referrer',
      cache:'force-cache',signal:controller.signal});
   const retry=r.headers.get('retry-after');
   if ([401,403,429].includes(r.status)||retry) return {blocked:true,retry};
   const mime=(r.headers.get('content-type')||'').split(';')[0].toLowerCase();
   const size=Number(r.headers.get('content-length'));
   const types=['image/jpeg','image/png','image/gif','image/webp'];
   if (r.status!==200) return {reason:`HTTP ${r.status}`};
   if (!types.includes(mime)) return {reason:'媒体类型不匹配'};
   if (size>maxBytes) return {reason:'超出媒体大小上限'};
   const reader=r.body.getReader(), chunks=[];
   let n=0;
   while (true) {
     const {done,value}=await reader.read();
     if (done) break;
     n+=value.byteLength;
     if (n>maxBytes) return {reason:'超出媒体大小上限'};
     chunks.push(value);
   }
   if (!n || (size && n!==size)) return {reason:'媒体内容不完整'};
   const data=await new Promise((resolve,reject)=>{
     const file=new FileReader();
     file.onload=()=>resolve(file.result.split(',')[1]);
     file.onerror=reject;
     file.readAsDataURL(new Blob(chunks,{type:mime}));
   });
   return {data,mime};
 } catch {return {reason:controller.signal.aborted?'下载超时（20 秒）':'网络请求失败'}}
 finally {clearTimeout(timer);controller.abort()}
}
