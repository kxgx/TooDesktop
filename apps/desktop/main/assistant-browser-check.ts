import { BrowserWindow, webContents } from 'electron'
import { randomUUID } from 'node:crypto'
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import assert from 'node:assert/strict'
import { AssistantBrowser, browserURL } from './assistant-browser.ts'
import { captureAssistantFrame } from './assistant-capture.ts'
import type { AgentService } from '../../../packages/agent/service.ts'
import type { LocalAIService } from '../../../packages/ai/service.ts'
import type { BrowserPage } from '../../../packages/contracts/browser.ts'

export async function checkAssistantBrowser(main: BrowserWindow, agent: AgentService, ai: LocalAIService, browser: AssistantBrowser, dataDir: string, report: string[]) {
  main.show();main.focus()
  const session = await agent.command({ type: 'assistant.create' }) as { id: string }
  const windowCount=BrowserWindow.getAllWindows().length
  await main.webContents.executeJavaScript(`document.querySelector('[data-session-id="${session.id}"]>button')?.click()`)
  const html = `<!doctype html><html lang="zh-CN"><meta charset="utf-8"><title>编程与网页验收</title><style>body{font:18px system-ui;padding:40px}input,button{padding:10px;margin:8px}canvas{display:block;background:#222}#out{height:80px}</style><h1>可交互网页</h1><label>名称<input aria-label="名称"></label><button id="go">开始游戏</button><p id="out">等待开始</p><canvas width="360" height="240"></canvas><script>document.querySelector('#go').onclick=()=>{document.querySelector('#out').textContent='游戏已开始：'+document.querySelector('input').value;const c=document.querySelector('canvas').getContext('2d');c.fillStyle='#e87191';c.fillRect(40,40,60,60)};document.addEventListener('keydown',e=>{if(e.key==='ArrowRight')document.body.dataset.moved='yes'})</script></html>`
  let index = 0
  ai.chat = async (_request, _signal, delta) => {
    const steps = agent.store.steps(session.id), page = steps.map(s => s.result?.payload).filter((p): p is BrowserPage => p?.kind === 'browser').at(-1)
    const file = agent.store.files(session.id).find(file => file.name === 'game.html')
    const next = [
      { name: 'file_write', arguments: { name: 'game.html', text: html } },
      { name: 'write', arguments: { path: 'check.js', content: 'console.log("CODE_RUN_OK")' } },
      { name: 'powershell', arguments: { command: 'node check.js', timeout: 20 } },
      { name: 'browser_open', arguments: { fileId: file?.id } },
      { name: 'browser_action', arguments: { action: 'fill', snapshot: page?.snapshot, ref: page?.controls.find(c => c.name === '名称')?.ref, text: '图零零' } },
      { name: 'browser_action', arguments: { action: 'click', snapshot: page?.snapshot, ref: page?.controls.find(c => c.name === '开始游戏')?.ref } },
      { name: 'browser_read', arguments: { screenshot: true } }
    ][index++]
    if (next) return { text: '', calls: [{ id: randomUUID(), ...next }], inputTokens: 100, outputTokens: 40 }
    const text = '代码已写入并运行，网页已填写、点击，并取得真实截图。'; delta(text); return { text, calls: [], inputTokens: 100, outputTokens: 40 }
  }
  await agent.command({ type: 'assistant.submit', sessionId: session.id, requestId: randomUUID(), text: '编程与网页流程验收（模型夹具）', tools: ['file_write','write','powershell','browser_open','browser_action','browser_read'], desktopReference: false })
  for (let i = 0; i < 250; i++) { if (agent.overview().tasks.some(t => t.sessionId === session.id && ['failed','completed'].includes(t.phase))) break; await new Promise(resolve => setTimeout(resolve, 100)) }
  const steps = agent.store.steps(session.id)
  assert.equal(agent.overview().tasks.find(t => t.sessionId === session.id)?.phase, 'completed')
  assert.equal(steps.length, 7); assert.ok(steps.every(s => s.state === 'completed'), JSON.stringify(steps.map(s => ({ tool: s.tool, state: s.state, error: s.state === 'failed' ? s.result?.text : undefined }))))
  assert.ok(steps.find(s => s.tool === 'powershell')?.result?.text.includes('CODE_RUN_OK'))
  const latest = await browser.read(session.id, true)
  assert.ok(latest.page.text.includes('游戏已开始：图零零')); assert.ok(latest.image!.length > 1000)
  writeFileSync(join(dataDir, 'assistant-browser-game.jpg'), Buffer.from(latest.image!, 'base64'))
  const contents = webContents.getAllWebContents().find(w => w.getURL() === latest.page.url)!
  assert.equal(BrowserWindow.getAllWindows().length,windowCount,'Browser must be embedded, not a new window')
  assert.ok(main.contentView.children.some(v=>'webContents' in v && v.webContents===contents),'Page is mounted in the main window')
  assert.deepEqual(await contents.executeJavaScript('({node:typeof process,require:typeof require,bridge:typeof window.too})'), { node: 'undefined', require: 'undefined', bridge: 'undefined' })
  const stale = latest.page
  await browser.action(session.id, { action: 'reload' })
  await assert.rejects(browser.action(session.id, { action: 'click', snapshot: stale.snapshot, ref: 2 }), /变化/)
  await browser.action(session.id, { action: 'press', key: 'ArrowRight' })
  assert.equal(await contents.executeJavaScript('document.body.dataset.moved'), 'yes')
  for (const url of ['file:///C:/Windows/win.ini', 'javascript:alert(1)', 'https://user:secret@example.com']) assert.throws(() => browserURL(url))
  await assert.rejects(browser.read(randomUUID(), false), /没有打开/)
  const cancelled = new AbortController(); cancelled.abort(); await assert.rejects(browser.open(session.id, { url: 'https://example.com' }, cancelled.signal))
  // Re-open the actual immutable HTML artifact through the same command as its Run button.
  const file = agent.store.files(session.id)[0]
  await agent.command({ type: 'assistant.file', sessionId: session.id, fileId: file.id, action: 'run' })
  await main.webContents.executeJavaScript(`(()=>{[...document.querySelectorAll('.assistant-session-row>button')].find(b=>b.title==='编程与网页流程验收（模型夹具）')?.click()})()`)
  await new Promise(resolve => setTimeout(resolve, 250)); main.show(); main.focus()
  main.setContentSize(1600,1000);await new Promise(r=>setTimeout(r,100))
  const split=await main.webContents.executeJavaScript(`document.querySelector('.assistant-dock-resizer').getBoundingClientRect().toJSON()`)
  const initial=await main.webContents.executeJavaScript(`document.querySelector('.assistant-workbench').getBoundingClientRect().width`)
  main.webContents.sendInputEvent({type:'mouseDown',x:Math.round(split.x+5),y:160,button:'left',clickCount:1})
  main.webContents.sendInputEvent({type:'mouseMove',x:Math.round(split.x-215),y:160,movementX:-220,movementY:0})
  await new Promise(r=>setTimeout(r,150))
  main.webContents.sendInputEvent({type:'mouseUp',x:Math.round(split.x-215),y:160,button:'left',clickCount:1})
  await new Promise(r=>setTimeout(r,150))
  const resized=await main.webContents.executeJavaScript(`document.querySelector('.assistant-workbench').getBoundingClientRect().width`)
  assert.ok(resized>initial+180,'Divider drag expands the pane')
  assert.equal(Number(await main.webContents.executeJavaScript(`localStorage.getItem('too-desktop.assistant-panel-width.v1')`)),resized)
  const viewport=await main.webContents.executeJavaScript(`document.querySelector('.assistant-browser-viewport').getBoundingClientRect().toJSON()`)
  const native=main.contentView.children.find(v=>'webContents' in v&&v.webContents===contents)!
  assert.equal(native.getBounds().width,Math.floor(viewport.width),'Native webpage follows divider width')
  await main.webContents.executeJavaScript(`document.querySelector('.assistant-dock-resizer').dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowRight',bubbles:true}))`)
  await new Promise(r=>setTimeout(r,100))
  assert.equal(await main.webContents.executeJavaScript(`document.querySelector('.assistant-workbench').getBoundingClientRect().width`),resized-20)
  for (const theme of ['light','dark']) for (const [width,height] of [[1060,720],[1320,900],[1600,1000]]) {
    main.setContentSize(width,height); await main.webContents.executeJavaScript(`document.documentElement.dataset.theme=${JSON.stringify(theme)}`)
    await new Promise(resolve => setTimeout(resolve, 100))
    assert.ok(await main.webContents.executeJavaScript(`!!document.querySelector('button[aria-label="运行网页 game.html"]')`))
    const bounds=await main.webContents.executeJavaScript(`document.querySelector('.assistant-browser-viewport').getBoundingClientRect().toJSON()`)
    const child=main.contentView.children.find(v=>'webContents' in v&&v.webContents===contents)!
    assert.ok(child);assert.equal(child.getBounds().x,Math.round(bounds.x));assert.ok(child.getBounds().y>=44);assert.ok(child.getBounds().x+child.getBounds().width<=width)
    assert.ok(await main.webContents.executeJavaScript(`document.querySelector('.assistant-chat-pane').getBoundingClientRect().width>=439`),'Resizing preserves readable chat width')
    writeFileSync(join(dataDir,`assistant-browser-page-${theme}-${width}.png`),(await contents.capturePage()).toPNG())
    writeFileSync(join(dataDir, `assistant-browser-${theme}-${width}.png`), (await captureAssistantFrame(main)).toPNG())
  }
  const choose=async(name:string)=>{await main.webContents.executeJavaScript(`document.querySelector('button[aria-label="添加面板"]').click()`);await new Promise(r=>setTimeout(r,80));await main.webContents.executeJavaScript(`[...document.querySelectorAll('[role=menuitem]')].find(b=>b.textContent==='${name}').click()`);await new Promise(r=>setTimeout(r,100))}
  await choose('文件')
  assert.ok(!main.contentView.children.some(v=>'webContents' in v&&v.webContents===contents),'Switching tabs detaches the native page')
  await choose('浏览器')
  assert.equal(contents.isDestroyed(),false,'Tab switch must retain the same browser')
  assert.ok(main.contentView.children.some(v=>'webContents' in v&&v.webContents===contents))
  await browser.action(session.id, { action: 'close' }); await assert.rejects(browser.read(session.id, false), /没有打开/)
  for(const theme of ['light','dark'])for(const [width,height]of [[1060,720],[1320,900],[1600,1000]]){
    main.setContentSize(width,height);await main.webContents.executeJavaScript(`document.documentElement.dataset.theme='${theme}'`)
    for(const name of ['文件']){await choose(name);writeFileSync(join(dataDir,`assistant-dock-${name}-${theme}-${width}.png`),(await captureAssistantFrame(main)).toPNG())}
  }
  const savedWidth=await main.webContents.executeJavaScript(`Number(localStorage.getItem('too-desktop.assistant-panel-width.v1'))`)
  const loaded=new Promise<void>(resolve=>main.webContents.once('did-finish-load',()=>resolve()));main.webContents.reload();await loaded;await new Promise(r=>setTimeout(r,250))
  await main.webContents.executeJavaScript(`document.querySelector('button[title="图零零助手"]').click()`);await new Promise(r=>setTimeout(r,200))
  await main.webContents.executeJavaScript(`document.querySelector('button[aria-label="工作文件"]').click()`);await new Promise(r=>setTimeout(r,150))
  assert.equal(await main.webContents.executeJavaScript(`document.querySelector('.assistant-workbench').getBoundingClientRect().width`),savedWidth,'Persisted width restores after renderer reload')
  report.push('Unified dock retains browser across file switches; captures file panel in both themes at three sizes')
  report.push('Real mouse drag resizes pane and native WebContentsView; width saved locally, keyboard adjustment and responsive limits exercised in light/dark three-size captures')
  report.push('real Pi IPC writes HTML and JS, runs bundled Node through PowerShell, opens sandboxed HTML, fills/clicks/reads/captures real page; source Run command and six theme/size embedded layouts; no additional BrowserWindow; stale refs, invalid schemes, session isolation and cancellation verified; inference is a fixture')
}
