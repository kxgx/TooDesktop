import type { BrowserWindow } from 'electron'
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import assert from 'node:assert/strict'

/** Observe actual renderer continuity while input, saves and snapshots update the graph. */
export async function checkCanvasStability(main: BrowserWindow, directory: string) {
  const js = (code: string) => main.webContents.executeJavaScript(code)
  await js(`(async()=>{
    await document.fonts.ready;
    const videoButton=document.querySelector('.generation-node-h3-generate .canvas-media-play');
    videoButton.click();
    await new Promise(r=>setTimeout(r,100));
    const video=document.querySelector('.generation-node-h3-generate video');
    video.muted=true;video.loop=true;await video.play();
  })()`)
  await new Promise(resolve => setTimeout(resolve, 250))
  await js(`(()=>{
    const surface=document.querySelector('.react-flow'), nodes=[...surface.querySelectorAll('.react-flow__node')];
    const video=surface.querySelector('video'), composer=surface.querySelector('.canvas-composer');
    const trace={frames:0,hiddenFrames:0,hiddenTransitions:0,removedEdges:0,mediaRemounts:0,resizeErrors:0,positions:[]};
    const observer=new MutationObserver(records=>{for(const r of records){
      if(r.type==='attributes'&&r.target.matches('.react-flow__node')&&r.oldValue?.includes('visibility: hidden'))trace.hiddenTransitions++;
      for(const n of r.removedNodes)if(n instanceof Element)trace.removedEdges+=Number(n.matches('.react-flow__edge'))+n.querySelectorAll('.react-flow__edge').length;
    }});
    observer.observe(surface,{subtree:true,childList:true,attributes:true,attributeFilter:['style'],attributeOldValue:true});
    const onError=e=>{if(e.message.includes('ResizeObserver'))trace.resizeErrors++};window.addEventListener('error',onError);
    let running=true;
    function frame(){if(!running)return;trace.frames++;
      if(nodes.some(n=>!n.isConnected||getComputedStyle(n).visibility==='hidden'))trace.hiddenFrames++;
      if(surface.querySelector('video')!==video)trace.mediaRemounts++;
      const r=composer.getBoundingClientRect();trace.positions.push([r.x,r.y]);requestAnimationFrame(frame);
    }requestAnimationFrame(frame);
    window.__canvasTraceStop=()=>{running=false;observer.disconnect();window.removeEventListener('error',onError);delete window.__canvasTraceStop;video.pause();return trace};
  })()`)
  // Real controlled input updates followed by automatic persistence / snapshot delivery.
  await js(`(async()=>{const e=document.querySelector('[aria-label="视频生成描述"]'),value=e.value;
    for(let i=0;i<8;i++){Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(e,value+' '.repeat(i%2));e.dispatchEvent(new Event('input',{bubbles:true}));await new Promise(r=>setTimeout(r,80))}
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(e,value);e.dispatchEvent(new Event('input',{bubbles:true}));
    await new Promise(r=>setTimeout(r,1100));
  })()`)
  const trace = await js('window.__canvasTraceStop()')
  writeFileSync(join(directory, 'canvas-stability.json'), JSON.stringify(trace, null, 2))
  assert.ok(trace.frames >= 30, 'Continuity check must sample real animation frames')
  assert.equal(trace.hiddenTransitions, 0, 'Editing / autosaving must not hide measured nodes')
  assert.equal(trace.hiddenFrames, 0, 'Existing nodes must remain visible on every sampled frame')
  assert.equal(trace.removedEdges, 0, 'Editing text must not tear down connected edges')
  assert.equal(trace.mediaRemounts, 0, 'Editing / saving must preserve the playing video element')
  assert.equal(trace.resizeErrors, 0, 'Canvas updates must settle without ResizeObserver loops')
  const [x,y]=trace.positions[0]
  assert.ok(trace.positions.every(([left,top]: number[]) => Math.abs(left-x)<1 && Math.abs(top-y)<1), 'Typing and saving must not move the attached composer')
}
