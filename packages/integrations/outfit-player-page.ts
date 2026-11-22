// A private Lively WebView2 page. There is no playlist timer here: DesktopPlayback owns rotation.
export function outfitPlayerPage(base:string,slot:number,kinds:('image'|'video')[],fit:string) {
  const config=JSON.stringify({base,slot,kinds,fit}).replace(/</g,'\\u003c')
  return `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; media-src ${new URL(base).origin}; img-src ${new URL(base).origin}; connect-src ${new URL(base).origin}; base-uri 'none'; form-action 'none'">
<style>html,body{margin:0;width:100%;height:100%;overflow:hidden;background:#000}video,img,canvas{position:absolute;inset:0;width:100%;height:100%;opacity:0;pointer-events:none;object-fit:${{cover:'cover',contain:'contain',stretch:'fill',center:'none'}[fit]||'cover'};object-position:center}canvas{z-index:1} .active{opacity:1}</style>
<body><script>
'use strict';
const config=${config},client=crypto.randomUUID(),elements=[],posters=[],callbacks=[],prepared=[],base=config.base;
let active=-1,selection=-1,latest,queue=Promise.resolve(),enginePaused=false,closed=false;
const waitFor=(element,check,events)=>new Promise((resolve,reject)=>{
  if(check())return resolve();
  const finish=error=>{clearTimeout(timer);for(const name of events)element.removeEventListener(name,ready);element.removeEventListener('error',failed);error?reject(error):resolve()};
  const ready=()=>{if(check())finish()},failed=()=>finish(Error('视频或图片无法解码'));
  const timer=setTimeout(()=>finish(Error('媒体准备超时')),30000);
  for(const name of events)element.addEventListener(name,ready);element.addEventListener('error',failed);ready();
});
async function report(path,data){const response=await fetch(base+path,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({client,...data})});if(!response.ok)throw Error('播放器确认失败')}
async function prepare(index){
  const video=config.kinds[index]==='video',element=document.createElement(video?'video':'img');
  elements[index]=element;document.body.appendChild(element);
  if(video){element.preload='auto';element.muted=true;element.playsInline=true;element.loop=true}
  element.src=base+'/media/'+index;
  if(video){
    element.load();await waitFor(element,()=>element.readyState>=2&&element.videoWidth>0,['loadeddata','canplay']);element.pause();
    const poster=document.createElement('canvas');poster.width=element.videoWidth;poster.height=element.videoHeight;
    poster.getContext('2d').drawImage(element,0,0);posters[index]=poster;document.body.appendChild(poster);
  }
  else{await element.decode()}
  prepared[index]=true;
}
function transport(state){
  for(let i=0;i<elements.length;i++)if(config.kinds[i]==='video'){
    const element=elements[i];element.volume=state.volume/100;element.muted=state.volume===0||state.audio===false;
    if(i!==active||state.paused||enginePaused)element.pause();
    else {
      if(posters[i]?.classList.contains('active')&&!callbacks[i]&&element.requestVideoFrameCallback){
        const selected=selection;
        callbacks[i]=element.requestVideoFrameCallback(()=>{callbacks[i]=undefined;if(i===active&&selection===selected&&!element.seeking)posters[i].classList.remove('active')});
      }
      element.play().catch(error=>{
      // A pending play promise is legitimately aborted by pause, seek or a newer selection.
      if(error.name!=='AbortError'&&i===active&&latest===state&&!state.paused&&!enginePaused&&!closed)void report('/error',{message:'视频无法开始播放',error: error.name,index:i}).catch(()=>{});
      });
    }
  }
}
async function apply(state){
  latest=state;await all;
  const index=state.selected[config.slot];
  if(!Number.isInteger(index)||!elements[index])throw Error('视频选择无效');
  if(selection!==state.selection){
    const next=elements[index],old=elements[active];
    // Retain the old decoded picture until the replacement has a real frame. Never clear src.
    if(config.kinds[index]==='video'){
      next.pause();next.muted=true;
      if(next.currentTime>0.001)next.currentTime=0;
      // WebView2 may suspend decoding behind fullscreen applications. The predecoded
      // first frame remains visible until a newly submitted video frame replaces it.
      posters[index].classList.add('active');
    }
    if(callbacks[active]){old.cancelVideoFrameCallback(callbacks[active]);callbacks[active]=undefined}
    next.classList.add('active');if(old&&old!==next){old.classList.remove('active');posters[active]?.classList.remove('active');if(config.kinds[active]==='video')old.pause()}
    active=index;selection=state.selection;
  }
  transport(state);
  const current=elements[active];
  await report('/ready',{version:state.version,prepared:prepared.filter(Boolean).length,index:active,time:current.currentTime||0,paused:current.paused??true,enginePaused,volume:current.volume??0,muted:current.muted??true,playing:elements.filter((e,i)=>config.kinds[i]==='video'&&!e.paused).length,width:current.videoWidth||current.naturalWidth,height:current.videoHeight||current.naturalHeight});
}
// Pause notification is part of Lively's documented web API. It never advances our queue.
function livelyWallpaperPlaybackChanged(data){try{enginePaused=JSON.parse(data).IsPaused;if(latest&&active>=0)transport(latest)}catch{}}
const all=Promise.all(config.kinds.map((_,i)=>prepare(i)));
all.catch(error=>{if(!closed)void report('/error',{message:error.message}).catch(()=>{})});
const stream=new EventSource(base+'/state?client='+client+'&slot='+config.slot);
stream.onmessage=event=>{const state=JSON.parse(event.data);queue=queue.then(()=>apply(state)).catch(error=>{if(!closed)void report('/error',{message:error.message,error:error.name}).catch(()=>{})})};
window.addEventListener('pagehide',()=>{closed=true;stream.close();for(const element of elements){if(element.tagName==='VIDEO')element.pause();element.removeAttribute('src')}});
</script></body>`
}
