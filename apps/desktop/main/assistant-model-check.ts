import { captureAssistantFrame } from './assistant-capture.ts'
import { checkSelectGeometry } from './select-check.ts'
import type { BrowserWindow } from 'electron'
import { writeFileSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import assert from 'node:assert/strict'
import type { AgentService } from '../../../packages/agent/service.ts'
import type { LocalAIService } from '../../../packages/ai/service.ts'
import type { AIChatRequest } from '../../../packages/contracts/assistant.ts'
import type { Application } from '../../../packages/core/application.ts'
import type { LocalAIStatus } from '../../../packages/contracts/index.ts'

/** Real Electron decode, Pi IPC and renderer; model output is a named fixture. */
export async function runAssistantModelUI(main: BrowserWindow, agent: AgentService, ai: LocalAIService, dataDir: string, report: string[],core:Application) {
  const delay = (ms = 150) => new Promise(resolve => setTimeout(resolve, ms))
  const js = <T = any>(code: string): Promise<T> => main.webContents.executeJavaScript(code)
  const click = async (label: string) => { await js(`(()=>{const b=[...document.querySelectorAll('button')].find(el=>el.getClientRects().length&&(el.getAttribute('aria-label')===${JSON.stringify(label)}||el.textContent.trim()===${JSON.stringify(label)}));if(!b||b.disabled)throw Error('Missing '+${JSON.stringify(label)});b.click()})()`); await delay() }
  const wait = async (code: string) => { for (let i = 0; i < 160; i++) { if (await js(code)) return; await delay(100) }; throw Error('Model UI wait: ' + code) }
  const fill = async (label: string, value: string, select = false) => { await js(`(()=>{const e=document.querySelector('${select ? 'select' : 'input'}[aria-label="${label}"]');Object.getOwnPropertyDescriptor(${select ? 'HTMLSelectElement' : 'HTMLInputElement'}.prototype,'value').set.call(e,${JSON.stringify(value)});e.dispatchEvent(new Event('${select ? 'change' : 'input'}',{bubbles:true}))})()`); await delay() }
  const captured: AIChatRequest[] = []
  ai.chat = async (request, _signal, delta) => { captured.push(request); const text = '图片传输测试夹具已收到像素。'; delta(text); return { text, calls: [], inputTokens: 100, outputTokens: 20 } }
  await click('新会话')
  // Generate known pixels in Chromium, then import through the same paste/drop paths as users.
  for (const [format, paste] of [['png', true], ['jpeg', false], ['webp', false]] as const) {
    await js(`(async()=>{const c=document.createElement('canvas');c.width=2400;c.height=1200;const ctx=c.getContext('2d');ctx.fillStyle='white';ctx.fillRect(0,0,2400,1200);ctx.fillStyle='red';ctx.fillRect(200,200,600,600);ctx.fillStyle='blue';ctx.beginPath();ctx.arc(1700,500,300,0,Math.PI*2);ctx.fill();const blob=await new Promise(resolve=>c.toBlob(resolve,'image/${format}'));const d=new DataTransfer();d.items.add(new File([blob],'视觉样例.${format}',{type:'image/${format}'}));document.querySelector('.assistant-composer-wrap').dispatchEvent(${paste ? "new ClipboardEvent('paste',{bubbles:true,clipboardData:d})" : "new DragEvent('drop',{bubbles:true,dataTransfer:d})"})})()`)
    await wait(`document.querySelector('.assistant-composer').textContent.includes('视觉样例.${format}')`)
  }
  const sessionId = agent.overview().sessions[0].id, files = agent.store.files(sessionId)
  assert.equal(files.length, 3); assert.ok(files.every(file => file.image?.width === 1600 && file.image.height === 800))
  const normalized = await agent.files.image(sessionId, files[0].id)
  writeFileSync(join(dataDir, 'vision-sample.jpg'), Buffer.from(normalized.data, 'base64'))
  await click('预览附件 视觉样例.png')
  await wait(`document.querySelector('.assistant-document-image img')?.naturalWidth===1600`)
  await fill('助手模型', '__manage__', true)
  // Exercise the production settings/IPC path with explicit download states, never fetch weights in UI tests.
  assert.ok(core.ai)
  const managedAI=core.ai,original={snapshot:managedAI.snapshot,install:managedAI.install,cancel:managedAI.cancelInstall}
  let state:LocalAIStatus={model:'qwen3.8:27b',state:'missing',stage:'首次使用时自动安装或校验 Qwen3.8',progress:0,completedBytes:0,totalBytes:19202006947},installs=0,cancels=0
  const emit=()=>main.webContents.send('too:event',{type:'snapshot',snapshot:core.snapshot()})
  managedAI.snapshot=()=>({...state})
  managedAI.install=()=>{installs++;state={...state,state:'installing',stage:'正在连接下载源 · Ollama 运行引擎',error:undefined};emit();return state}
  managedAI.cancelInstall=async()=>{cancels++;state={...state,state:'missing',stage:'已暂停，下载断点已保留'};emit();return state}
  try{
    emit();await delay();await click('下载模型');assert.equal(installs,1);await wait(`document.querySelector('.h3-setup').textContent.includes('正在连接下载源')`)
    state={...state,stage:'正在下载 · Ollama 运行引擎',completedBytes:5000000,progress:5000000/state.totalBytes,download:{phase:'downloading',file:'Ollama 运行引擎',source:'twds.dl.sourceforge.net',attempt:1,completedBytes:5000000,totalBytes:1460134793,bytesPerSecond:2100000}};emit();await delay()
    for(const theme of ['light','dark'])for(const [width,height] of [[1060,720],[1320,900],[1600,1000]]){
      main.setContentSize(width,height);await fill('界面主题',theme,true);await delay()
      assert.ok(await js(`(()=>{const p=document.querySelector('.assistant-managed-model'),b=[...p.querySelectorAll('button')].find(b=>b.textContent==='暂停下载'),r=b?.getBoundingClientRect();return p.scrollWidth<=p.clientWidth&&r&&r.left>=0&&r.right<=innerWidth&&r.top>=0&&r.bottom<innerHeight})()`))
      writeFileSync(join(dataDir,`assistant-qwen-download-${theme}-${width}.png`),(await captureAssistantFrame(main)).toPNG())
    }
    await click('暂停下载');assert.equal(cancels,1);await click('继续下载');assert.equal(installs,2)
    state={...state,state:'error',stage:'本地 AI 处理失败',error:'测试下载未完成（测试源 / CONNECT_TIMEOUT）。已保留下载断点。'};emit();await delay()
    assert.ok(await js(`document.querySelector('.h3-setup [role="alert"]').textContent.includes('CONNECT_TIMEOUT')`));await click('继续下载');assert.equal(installs,3)
    report.push('managed Qwen download button through real IPC; immediate connecting, byte/source/speed progress, pause/resume and error/retry fixtures; six light/dark layouts; no model download')
  }finally{managedAI.snapshot=original.snapshot;managedAI.install=original.install;managedAI.cancelInstall=original.cancel;emit()}
  const flash = managedAI.flashNext, originalFlash = { snapshot: flash.snapshot, install: flash.install, cancel: flash.cancelInstall }
  let flashState: LocalAIStatus = { model: 'qwen3.8-flash-next:ud-q4-k-xl', state: 'missing', stage: 'Flash-Next 尚未安装', progress: 0, completedBytes: 0, totalBytes: flash.installation.totalBytes }, flashInstalls = 0, flashCancels = 0
  flash.snapshot = () => ({ ...flashState })
  flash.install = () => { flashInstalls++; flashState = { ...flashState, state: 'installing', stage: '下载 Flash-Next · 国内 ModelScope', completedBytes: 20000000000, progress: .17 }; emit(); return flashState }
  flash.cancelInstall = async () => { flashCancels++; flashState = { ...flashState, state: 'missing', stage: 'Flash-Next 已暂停，下载断点已保留' }; emit(); return flashState }
  try {
    emit(); await delay()
    await js(`[...document.querySelectorAll('.assistant-model-settings nav button')].find(b=>b.textContent.includes('Flash-Next')).click()`); await delay()
    await click('下载模型'); assert.equal(flashInstalls, 1)
    await wait(`document.querySelector('.assistant-managed-model').textContent.includes('国内 ModelScope')`)
    for (const theme of ['light', 'dark']) for (const [width, height] of [[1060,720],[1320,900],[1600,1000]]) {
      main.setContentSize(width, height); await fill('界面主题', theme, true); await delay()
      assert.ok(await js(`(()=>{const p=document.querySelector('.assistant-managed-model'),b=[...p.querySelectorAll('button')].find(b=>b.textContent==='暂停下载'),r=b?.getBoundingClientRect();return p.scrollWidth<=p.clientWidth&&r&&r.left>=0&&r.right<=innerWidth&&r.bottom<innerHeight})()`))
      writeFileSync(join(dataDir, `assistant-flash-next-${theme}-${width}.png`), (await captureAssistantFrame(main)).toPNG())
    }
    await click('暂停下载'); assert.equal(flashCancels, 1); assert.equal(cancels, 1)
    report.push('Flash-Next separate managed choice; actual install/pause IPC routes only selected model; ModelScope status and six light/dark layouts; download/inference are explicit fixtures')
  } finally { flash.snapshot = originalFlash.snapshot; flash.install = originalFlash.install; flash.cancelInstall = originalFlash.cancel; emit() }
  const iq4 = managedAI.qwenIq4, originalIq4 = { snapshot: iq4.snapshot, install: iq4.install, cancel: iq4.cancelInstall }
  let iq4State: LocalAIStatus = { model: 'qwen3.8-27b:ud-iq4-xs', state: 'missing', stage: 'Qwen 27B IQ4 尚未安装', progress: 0, completedBytes: 0, totalBytes: iq4.installation.totalBytes }, iq4Installs = 0, iq4Cancels = 0
  iq4.snapshot = () => ({ ...iq4State })
  iq4.install = () => { iq4Installs++; iq4State = { ...iq4State, state: 'installing', stage: '下载 Qwen 27B IQ4 · 国内 ModelScope', completedBytes: 2000000000, progress: .17 }; emit(); return iq4State }
  iq4.cancelInstall = async () => { iq4Cancels++; iq4State = { ...iq4State, state: 'missing', stage: 'Qwen 27B IQ4 已暂停，下载断点已保留' }; emit(); return iq4State }
  try {
    emit(); await delay()
    await js(`[...document.querySelectorAll('.assistant-model-settings nav button')].find(b=>b.textContent.includes('IQ4')).click()`); await delay()
    await click('下载模型'); assert.equal(iq4Installs, 1)
    await wait(`document.querySelector('.assistant-managed-model').textContent.includes('国内 ModelScope')`)
    for (const theme of ['light', 'dark']) for (const [width, height] of [[1060,720],[1320,900],[1600,1000]]) {
      main.setContentSize(width, height); await fill('界面主题', theme, true); await delay()
      assert.ok(await js(`(()=>{const p=document.querySelector('.assistant-managed-model'),b=[...p.querySelectorAll('button')].find(b=>b.textContent==='暂停下载'),r=b?.getBoundingClientRect();return p.scrollWidth<=p.clientWidth&&r&&r.left>=0&&r.right<=innerWidth&&r.bottom<innerHeight})()`))
      writeFileSync(join(dataDir, `assistant-iq4-next-${theme}-${width}.png`), (await captureAssistantFrame(main)).toPNG())
    }
    await click('暂停下载'); assert.equal(iq4Cancels, 1); assert.equal(cancels, 1)
    report.push('Qwen 27B IQ4 separate managed choice; actual install/pause IPC routes only selected model; ModelScope status and six light/dark layouts; download/inference are explicit fixtures')
  } finally { iq4.snapshot = originalIq4.snapshot; iq4.install = originalIq4.install; iq4.cancelInstall = originalIq4.cancel; emit() }
  await click('添加模型')
  await fill('模型显示名称', '远程视觉 · 测试配置')
  await fill('模型运行位置', 'remote', true); await fill('模型接口协议', 'openai-compatible', true)
  await fill('模型接口地址', 'https://example.invalid/v1'); await fill('模型ID', 'vision-fixture'); await fill('模型API密钥', 'fixture-key-no-real-credential')
  await click('保存模型'); await wait(`document.querySelector('.assistant-model-notice')?.textContent.includes('已保存')`)
  const remote = agent.overview().models!.find(profile => profile.location === 'remote')!
  assert.ok(remote.hasKey); assert.ok(!JSON.stringify(agent.overview()).includes('fixture-key'))
  assert.ok(!readFileSync(join(dataDir, 'model-ui/models.json'), 'utf8').includes('fixture-key'))
  assert.equal(await js(`document.querySelector('input[aria-label="模型API密钥"]').value`), '')
  for (const theme of ['light', 'dark']) for (const [width, height] of [[1060,720], [1320,900], [1600,1000]]) {
    main.setContentSize(width, height); await fill('界面主题', theme, true); await delay()
    assert.ok(await js(`(()=>{const e=document.querySelector('.assistant-settings-page'),r=e.getBoundingClientRect();return r.left>=0&&r.right<=innerWidth&&r.bottom<=innerHeight&&e.scrollWidth<=e.clientWidth})()`))
    writeFileSync(join(dataDir, `assistant-model-settings-${theme}-${width}.png`), (await captureAssistantFrame(main)).toPNG())
    await checkSelectGeometry(main, dataDir, `assistant-model-settings-${theme}-${width}`)
  }
  // Close via the existing modal button, preserving the image draft.
  await click('返回对话')
  await fill('助手模型', remote.id, true)
  await wait(`document.querySelector('.assistant-route-note')?.textContent.includes('example.invalid')`)
  for (const theme of ['light', 'dark']) for (const [width, height] of [[1060,720], [1320,900], [1600,1000]]) {
    main.setContentSize(width, height); await fill('界面主题', theme, true); await delay()
    assert.ok(await js(`(()=>{const e=document.querySelector('.assistant-composer'),b=document.querySelector('button[aria-label="发送消息"]'),r=b.getBoundingClientRect();return e.scrollWidth<=e.clientWidth&&r.right<=e.getBoundingClientRect().right&&r.bottom<=innerHeight-24&&!b.disabled})()`))
    writeFileSync(join(dataDir, `assistant-images-${theme}-${width}.png`), (await captureAssistantFrame(main)).toPNG())
  }
  await fill('助手模型', 'managed-qwen', true)
  await click('发送消息'); await wait(`document.querySelector('.assistant-message.formatted') || document.querySelector('.assistant-turn-status.completed')`)
  assert.equal(captured.length, 1); assert.equal(captured[0].messages.findLast(message => message.role === 'user')?.images?.length, 3)
  assert.ok(await js(`document.querySelectorAll('.assistant-message.user .assistant-attachment img').length===3`))
  assert.ok(!await js(`!!document.querySelector('.assistant-error')`))
  report.push('PNG paste + JPEG/WebP drop, real Electron normalization 2400→1600, image side preview and attachment-only message through Pi; six image/settings layouts; saved DPAPI key absent from renderer responses and plaintext file; explicit remote destination; no real remote API call')
}
