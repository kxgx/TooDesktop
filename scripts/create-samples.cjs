// Original procedural fixtures; these are not AI-generated artwork.
const { app, BrowserWindow } = require('electron')
const { join } = require('node:path')
const fs = require('node:fs')
app.whenReady().then(async () => {
  const output = join(__dirname, '../resources/samples'); fs.mkdirSync(output, { recursive: true })
  const win = new BrowserWindow({ show: false, webPreferences: { sandbox: true, contextIsolation: true, backgroundThrottling: false } })
  await win.loadURL('data:text/html,<html><body style="margin:0"><canvas id="art" width="1920" height="1080"></canvas></body></html>')
  const result = await win.webContents.executeJavaScript(`(async () => {
    const canvas=document.getElementById('art'), ctx=canvas.getContext('2d');
    function draw(p,t=0) {
      const [bg,c1,c2]=p; const w=canvas.width,h=canvas.height;
      ctx.fillStyle=bg;ctx.fillRect(0,0,w,h);
      let glow=ctx.createRadialGradient(w*.7,h*.2,10,w*.6,h*.4,w*.8);glow.addColorStop(0,c1);glow.addColorStop(1,bg);ctx.fillStyle=glow;ctx.fillRect(0,0,w,h);
      for(let i=50;i>=0;i--){ const y=h*.3+i*13, shift=Math.sin(t*.6+i*.08)*35;
        const grad=ctx.createLinearGradient(0,y,w,h);grad.addColorStop(0,bg);grad.addColorStop(.48,c2);grad.addColorStop(.8,c1);grad.addColorStop(1,bg);
        ctx.beginPath();ctx.moveTo(-100,h+100);ctx.bezierCurveTo(w*.08,y+250,w*.35,y+240+shift,w*.65,y-70+shift);ctx.bezierCurveTo(w*.95,y-450,w*1.1,y-310,w+100,y-240);ctx.lineTo(w+100,h+100);ctx.closePath();ctx.fillStyle=grad;ctx.globalAlpha=.045+i*.0008;ctx.fill();ctx.globalAlpha=1;
        ctx.beginPath();ctx.moveTo(-80,y+350);ctx.bezierCurveTo(w*.25,y+280,w*.42,y+100+shift,w*.69,y-100+shift);ctx.bezierCurveTo(w*.91,y-350,w*.96,y-380,w+100,y-290);ctx.strokeStyle=c2;ctx.globalAlpha=.06;ctx.lineWidth=1.3;ctx.stroke();ctx.globalAlpha=1;
      }
      let vignette=ctx.createRadialGradient(w*.6,h*.4,w*.1,w*.5,h*.5,w*.75);vignette.addColorStop(0,'#00000000');vignette.addColorStop(1,'#000000aa');ctx.fillStyle=vignette;ctx.fillRect(0,0,w,h);
    }
    const palettes=[['#12231e','#60958d','#bfdebe'],['#131c31','#647fa7','#b5cfef'],['#2d1a20','#b28175','#f0c7a6']];
    const stills=palettes.map(p=>{draw(p);return canvas.toDataURL('image/png').split(',')[1]});
    canvas.width=1280;canvas.height=720;draw(palettes[0]);
    const stream=canvas.captureStream(30), recorder=new MediaRecorder(stream,{mimeType:'video/webm;codecs=vp9',videoBitsPerSecond:3500000});const chunks=[];
    recorder.ondataavailable=e=>{if(e.data.size)chunks.push(e.data)};
    const stopped=new Promise(resolve=>recorder.onstop=resolve);recorder.start();const start=performance.now();
    const timer=setInterval(()=>draw(palettes[0],(performance.now()-start)/1000),33);
    await new Promise(resolve=>setTimeout(resolve,8000));clearInterval(timer);recorder.stop();await stopped;stream.getTracks().forEach(t=>t.stop());
    const bytes=new Uint8Array(await new Blob(chunks,{type:'video/webm'}).arrayBuffer());let binary='';for(let i=0;i<bytes.length;i+=8192)binary+=String.fromCharCode(...bytes.subarray(i,i+8192));
    return {stills,video:btoa(binary)};
  })()`)
  for (const [i, name] of ['浮光 · 苔绿', '潮汐 · 雾蓝', '暮色 · 赤陶'].entries()) fs.writeFileSync(join(output, `${name}.png`), Buffer.from(result.stills[i], 'base64'))
  fs.writeFileSync(join(output, '浮光流动 · 动态样例.webm'), Buffer.from(result.video, 'base64'))
  console.log('Original sample media generated.');win.destroy();app.quit()
}).catch(error=>{console.error(error);app.exit(1)})
