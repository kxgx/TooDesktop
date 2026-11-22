import { AssistantBrowser } from './assistant-browser.ts'
import { checkAssistantBrowser } from './assistant-browser-check.ts'
import { captureAssistantFrame } from './assistant-capture.ts'
import { checkSelectGeometry } from './select-check.ts'
import type { BrowserWindow } from 'electron'
import { clipboard, safeStorage } from 'electron'
import { join, resolve } from 'node:path'
import { writeFileSync } from 'node:fs'
import { randomUUID } from 'node:crypto'
import assert from 'node:assert/strict'
import { AgentService } from '../../../packages/agent/service.ts'
import type { Application } from '../../../packages/core/application.ts'
import type { AIChatRequest, AIChatResult } from '../../../packages/contracts/assistant.ts'
import type { LocalAIService } from '../../../packages/ai/service.ts'
import type { DiagnosticLog } from '../../../packages/core/diagnostics.ts'
import type { GenerationJob } from '../../../packages/contracts/index.ts'
import { assistantPDF } from '../../../scripts/fixtures/assistant-pdf.ts'
import { prepareAssistantImage } from './assistant-image.ts'
import { ModelRouter } from '../../../packages/ai/model-router.ts'
import { InferenceResources } from '../../../packages/ai/resources.ts'
import { runAssistantModelUI } from './assistant-model-check.ts'
import { runAssistantProjectUI } from './assistant-project-check.ts'

const delay = (ms = 150) => new Promise(resolve => setTimeout(resolve, ms))
/** Isolated renderer fixture: real Pi host and IPC; no inference and no Windows mutation. */
export async function runAssistantCheck(main: BrowserWindow, core: Application, dataDir: string, diagnostics: DiagnosticLog) {
  main.showInactive()
  main.webContents.debugger.attach('1.3')
  // A hidden window pauses compositor transitions. Use the product's existing
  // reduced-motion styles so captures show the settled theme, not an in-between frame.
  await main.webContents.debugger.sendCommand('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] })
  await core.assistant?.close()
  let mode: 'success' | 'wait' | 'fail' | 'foundation' = 'success', index = 0, foundationIndex = 0
  const asset = core.store.assets().find(asset => asset.kind === 'image')!, display = core.snapshot().displays[0]
  const fixtureJob = { id: randomUUID(), projectId: randomUUID(), state: 'running', progress: .42, stage: '正在采样画面', createdAt: new Date().toISOString(), updatedAt: new Date().toISOString(), input: { variant: 'fl2va', durationSeconds: 6, resolution: '720p', aspectRatio: '16:9', references: [] } } as unknown as GenerationJob
  const originalSnapshot = core.snapshot.bind(core)
  // Test data is confined to this disposable renderer process; no GPU job is started.
  core.snapshot = () => ({ ...originalSnapshot(), generationJobs: [fixtureJob] })
  const ai = { chat: async (_request: AIChatRequest, signal: AbortSignal, delta: (text: string) => void, progress: (stage: string, waiting: boolean) => void): Promise<AIChatResult> => {
    if (mode === 'wait') { progress('视频生成正在使用本地资源，结束后继续', true); await new Promise<void>((_, reject) => { if (signal.aborted) return reject(signal.reason); signal.addEventListener('abort', () => reject(signal.reason), { once: true }) }) }
    if (mode === 'fail') throw new Error('连接中断，请重试或复制诊断')
    progress('正在本地处理', false)
    if (mode === 'foundation') {
      const file = core.assistant!.store.files(core.assistant!.overview().tasks[0].sessionId).find(file => file.kind === 'input')!
      const next = [
        { name: 'files_list', arguments: {} },
        { name: 'file_read', arguments: { fileId: file.id, page: 1, offset: 0, limit: 10000 } },
        { name: 'file_read', arguments: { fileId: core.assistant!.store.files(core.assistant!.overview().tasks[0].sessionId).filter(file => file.kind === 'input')[1].id, page: 1, offset: 0, limit: 10000 } },
        { name: 'task_plan', arguments: { steps: [{ text: '阅读两份资料', state: 'completed' }, { text: '整理成果', state: 'running' }] } },
        { name: 'ask_user', arguments: { question: '这份总结主要给谁看？', options: ['项目负责人', '执行同事'] } },
        { name: 'file_write', arguments: { name: '项目总结.md', text: '# 项目总结\n\n预算 1200，实际 900，节约 300。\n\n| 预算 | 实际 | 节约 |\n| --- | --- | --- |\n| 1200 | 900 | 300 |\n\n来源：预算说明.txt，第 1 段。\n\n面向项目负责人，优先展示结论与下一步。' } },
        { name: 'task_plan', arguments: { steps: [{ text: '阅读两份资料', state: 'completed' }, { text: '整理成果', state: 'completed' }] } }
      ][foundationIndex++]
      if (next) return { text: '', calls: [{ id: randomUUID(), ...next }], inputTokens: 100, outputTokens: 30 }
      const text = foundationIndex > 8 ? '下周可以先确认交付范围，再同步预算和负责人，最后安排一次进展复核。' : '项目总结已保存。**本期实际支出 900，比预算节约 300。**\n\n- 预算与实际数据已核对，结余金额单独列出。\n- 总结面向项目负责人，优先展示结论与下一步。\n\n完整内容在下面的文件中，可以继续修改。'
      delta(text); return { text, calls: [], inputTokens: 100, outputTokens: 80 }
    }
    const next = [
      { name: 'desktop_status', arguments: {} },
      { name: 'assets_search', arguments: { query: '' } },
      { name: 'generation_status', arguments: {} },
      { name: 'wallpaper_apply', arguments: { assetId: asset.id, displayId: display.id, scope: 'display', fit: 'cover' } }
    ][index++]
    const calls = next ? [{ id: randomUUID(), ...next }] : []
    const text = calls.length ? '' : _request.messages.at(-1)?.content.includes('长回复') ? '这是一段用于验证长对话滚动的回复。\n\n'.repeat(70) : `已把 **${asset.name}** 应用到主显示器。\n\n画面采用裁剪铺满，你可以继续调整其他屏幕。`
    for (const part of text.match(/.{1,8}/gs) || []) { signal.throwIfAborted(); delta(part); await delay(12) }
    return { text, calls, inputTokens: 100, outputTokens: 30 }
  } } as unknown as LocalAIService
  const browser = new AssistantBrowser(() => main, tabs => { if (main && !main.isDestroyed()) main.webContents.send('too:event',{type:'browser',tabs}) })
  core.assistant = new AgentService(join(dataDir, 'assistant-ui'), { node: resolve('.runtime/node/node.exe'), host: resolve('out/main/agent-host.js') }, ai, { snapshot: () => core.snapshot(), request: async command => {
    if (command.type !== 'wallpaper.apply') throw new Error('Fixture only accepts wallpaper apply')
    core.store.saveSettings({ ...core.store.settings(), wallpaperId: command.assetId, wallpaperFit: command.fit || 'cover', wallpaperLayout: command.scope === 'display' ? 'per-display' : command.scope || 'single', wallpaperAssignments: [{ displayId: display.id, assetId: command.assetId }] })
    core.wallpaperStatus = '壁纸已启用（界面验证夹具）'; return { ok: true }
  } }, update => main.webContents.send('too:event', { type: 'assistant', update }), (level, message, details) => {
    diagnostics.record(level, 'assistant', message, details)
  }, { browser, async reveal() {}, async folder() {}, image: prepareAssistantImage }, new ModelRouter(join(dataDir, 'model-ui'), ai, new InferenceResources(), { encrypt: value => safeStorage.encryptString(value).toString('base64'), decrypt: value => safeStorage.decryptString(Buffer.from(value, 'base64')) }))
  const js = async <T = any>(script: string): Promise<T> => { try { return await main.webContents.executeJavaScript(script) } catch(error) { throw new Error(`Assistant UI check failed at: ${script.slice(0,300)}`, {cause:error}) } }
  const click = async (label: string) => { await js(`(()=>{const label=${JSON.stringify(label)};const button=[...document.querySelectorAll('button')].find(el=>el.getClientRects().length&&(el.getAttribute('aria-label')===label||el.textContent.trim()===label));if(!button||button.disabled)throw Error('Unavailable button '+label);button.click()})()`); await delay() }
  const fill = async (text: string) => { await js(`(()=>{const el=document.querySelector('textarea[aria-label="发送给图零零"]');Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(el,${JSON.stringify(text)});el.dispatchEvent(new Event('input',{bubbles:true}));el.focus()})()`); await delay(50) }
  const waitFor = async (expression: string) => { for (let i = 0; i < 160; i++) { if (await js(expression)) return; await delay(100) }; throw new Error(`UI wait failed: ${expression}`) }
  const key = async (keyCode: string) => {
    main.webContents.sendInputEvent({ type: 'keyDown', keyCode })
    if (keyCode === 'Enter') main.webContents.sendInputEvent({ type: 'char', keyCode: '\r' })
    main.webContents.sendInputEvent({ type: 'keyUp', keyCode }); await delay()
  }
  const report: string[] = []
  await click('图零零助手')
  await waitFor(`document.querySelector('.assistant-welcome') && !document.querySelector('.assistant-error')`)
  for (const theme of ['light', 'dark']) for (const [width, height] of [[1060,720], [1320,900], [1600,1000]]) {
    main.setContentSize(width, height)
    await js(`(()=>{const select=document.querySelector('select[aria-label="界面主题"]');Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,'value').set.call(select,${JSON.stringify(theme)});select.dispatchEvent(new Event('change',{bubbles:true}))})()`); await delay(200)
    const layout = await js(`(()=>{const root=document.documentElement,c=document.querySelector('.assistant-composer').getBoundingClientRect(),s=document.querySelector('.assistant-workspace').getBoundingClientRect();return {overflow:root.scrollWidth>root.clientWidth,composer:c.bottom<=s.bottom,top:document.querySelector('.appbar').getBoundingClientRect().height,side:document.querySelector('.studio-sidebar').getBoundingClientRect().width}})()`)
    assert.equal(layout.overflow, false); assert.equal(layout.composer, true); assert.equal(layout.top, 44)
    writeFileSync(join(dataDir, `assistant-new-${theme}-${width}.png`), (await captureAssistantFrame(main)).toPNG())
    await checkSelectGeometry(main, dataDir, `assistant-new-${theme}-${width}`)
    await click('添加参考')
    assert.ok(await js(`(()=>{const b=document.querySelector('button[aria-label="添加参考"]').getBoundingClientRect(),m=document.querySelector('.assistant-add-menu').getBoundingClientRect();return Math.abs(b.left-m.left)<1&&Math.abs(b.top-m.bottom-4)<1&&m.top>=0&&m.right<=innerWidth})()`), 'Reference menu aligns to its own trigger, not the composer row')
    writeFileSync(join(dataDir, `assistant-reference-menu-${theme}-${width}.png`), (await captureAssistantFrame(main)).toPNG())
    await key('Escape')
    await click('更多页面操作')
    assert.ok(await js(`(()=>{const b=document.querySelector('button[aria-label="更多页面操作"]').getBoundingClientRect(),m=document.querySelector('.header-more-menu').getBoundingClientRect();return Math.abs(b.right-m.right)<1&&m.left>=0&&m.right<=innerWidth&&m.top>=b.bottom})()`))
    writeFileSync(join(dataDir, `assistant-header-menu-${theme}-${width}.png`), (await captureAssistantFrame(main)).toPNG())
    await key('Escape')
    assert.equal(await js(`document.activeElement.getAttribute('aria-label')`), '更多页面操作')
  }
  report.push('six light/dark layouts, fixed shell, composer visibility')
  await click('添加参考'); await click('引用当前桌面状态')
  assert.equal(await js(`!!document.querySelector('.assistant-reference')`), true)
  await fill('把这张壁纸应用到主屏')
  await js(`document.querySelector('textarea').dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',code:'Enter',isComposing:true,bubbles:true}))`)
  assert.equal(core.assistant.overview().tasks.length, 0)
  await click('发送消息'); await waitFor(`document.querySelector('.assistant-turn-status.completed')`)
  assert.equal(core.assistant.store.steps(core.assistant.overview().sessions[0].id).length, 4)
  assert.equal(await js(`document.querySelectorAll('.agent-tool-card[data-state="completed"]').length`), 4)
  report.push('IME Enter does not submit; real Pi IPC renders four typed tool cards')
  for (const theme of ['light', 'dark']) for (const [width, height] of [[1060,720], [1320,900], [1600,1000]]) {
    main.setContentSize(width,height)
    await js(`(()=>{const s=document.querySelector('select[aria-label="界面主题"]');s.value='${theme}';s.dispatchEvent(new Event('change',{bubbles:true}))})()`); await delay(200)
    await js(`document.querySelector('[data-tool="assets_search"]').scrollIntoView({block:'start'})`); await delay()
    assert.equal(await js(`document.documentElement.scrollWidth>innerWidth || document.querySelector('.assistant-scroll').scrollWidth>document.querySelector('.assistant-scroll').clientWidth`), false)
    assert.equal(await js(`document.querySelector('.appbar').getBoundingClientRect().height`), 44)
    writeFileSync(join(dataDir, `assistant-cards-${theme}-${width}.png`), (await captureAssistantFrame(main)).toPNG())
  }
  main.setContentSize(1320,900)
  main.focus(); main.webContents.focus(); await delay(200)
  await js(`document.querySelector('[data-tool="desktop_status"] .agent-card-header').focus()`)
  assert.equal(await js(`document.activeElement.matches('[data-tool="desktop_status"] .agent-card-header')`), true)
  await key('Enter')
  assert.equal(await js(`document.querySelector('[data-tool="desktop_status"] .agent-card-header').getAttribute('aria-expanded')`), 'true')
  const monitorRatio = await js(`(()=>{const r=document.querySelector('.agent-monitor').getBoundingClientRect();return r.width/r.height})()`)
  assert.ok(Math.abs(monitorRatio - display.bounds.width / display.bounds.height) < .02)
  await js(`document.querySelector('[data-tool="desktop_status"]').scrollIntoView({block:'start'})`); await delay()
  writeFileSync(join(dataDir, 'assistant-desktop-dark.png'), (await captureAssistantFrame(main)).toPNG())
  await key('Enter')
  await js(`document.querySelector('[data-tool="wallpaper_apply"]').scrollIntoView({block:'start'})`); await delay()
  writeFileSync(join(dataDir, 'assistant-wallpaper-dark.png'), (await captureAssistantFrame(main)).toPNG())
  await click('查看素材'); assert.equal(await js(`!!document.querySelector('dialog[open]')`), true)
  await key('Escape')
  assert.equal(await js(`!!document.querySelector('dialog[open]')`), false)
  await js(`document.querySelector('[data-tool="assets_search"]').scrollIntoView({block:'start'})`)
  await js(`document.querySelectorAll('.agent-asset-choice')[1].focus()`); await key('Enter')
  assert.equal(await js(`document.querySelectorAll('.agent-asset-choice')[1].getAttribute('aria-pressed')`), 'true')
  assert.equal(await js(`!!document.querySelector('[data-tool="assets_search"] .agent-apply-controls')`), false)
  await click('设为壁纸')
  await js(`document.querySelector('select[aria-label="卡片壁纸适配方式"]').focus()`); await key('Enter')
  assert.equal(await js(`document.querySelector('select[aria-label="卡片壁纸适配方式"]').matches(':open')`), true)
  await key('Escape')
  const inferenceCount = index
  await click('应用到桌面'); await waitFor(`document.querySelectorAll('[data-tool="wallpaper_apply"][data-state="completed"]').length===2`)
  assert.equal(index, inferenceCount)
  await click('核对当前桌面'); await waitFor(`document.querySelectorAll('[data-tool="desktop_status"]').length===2`)
  assert.equal(index, inferenceCount)
  // Project the live job into the existing card; its stored query receipt stays immutable.
  fixtureJob.progress = .78; fixtureJob.updatedAt = new Date().toISOString()
  main.webContents.send('too:event', { type: 'snapshot', snapshot: core.snapshot() })
  await waitFor(`document.querySelector('.agent-job progress')?.value===.78`)
  assert.equal(await js(`!!document.querySelector('dialog[open]')`), false)
  await js(`document.querySelector('[data-tool="generation_status"]').scrollIntoView({block:'start'})`); await delay()
  writeFileSync(join(dataDir, 'assistant-generation-dark.png'), (await captureAssistantFrame(main)).toPNG())
  await click('查看任务'); assert.equal(await js(`!!document.querySelector('[aria-label="任务中心"]')`), true)
  await click('关闭任务中心')
  const historyText = await js(`document.querySelector('[data-tool="wallpaper_apply"]').textContent`)
  main.webContents.send('too:event', { type: 'snapshot', snapshot: { ...core.snapshot(), assets: [] } })
  await waitFor(`document.querySelector('[data-tool="wallpaper_apply"]').textContent.includes('素材已移除')`)
  assert.ok(historyText.includes(asset.name)); assert.equal(await js(`document.querySelector('[data-tool="wallpaper_apply"]').textContent.includes(${JSON.stringify(asset.name)})`), true)
  assert.equal(await js(`document.querySelector('.agent-apply-controls button.primary').disabled`), true)
  main.webContents.send('too:event', { type: 'snapshot', snapshot: core.snapshot() }); await delay()
  report.push('six typed-card theme/layout captures; keyboard collapse, selection, native picker and Esc; card apply and reread make no inference; live job progress and focused task drawer; removed asset preserves receipt and disables apply')
  await fill('保留这条未发送的草稿'); await click('新会话')
  await click('把这张壁纸应用到主屏'); assert.equal(await js(`document.querySelector('textarea').value`), '保留这条未发送的草稿')
  report.push('inline media viewer closes with Esc; session switching preserves drafts')
  mode = 'wait'; await fill('等待资源'); await click('发送消息'); await waitFor(`document.querySelector('.assistant-turn-status.waiting-resource')`)
  await fill('请保留原来的要求，再补充这一点');
  await waitFor(`!document.querySelector('select[aria-label="消息发送方式"] option[value="steer"]').disabled`)
  for (const theme of ['light', 'dark']) for (const [width, height] of [[1060,720], [1320,900], [1600,1000]]) {
    main.setContentSize(width, height)
    await js(`(()=>{const s=document.querySelector('select[aria-label="界面主题"]');s.value='${theme}';s.dispatchEvent(new Event('change',{bubbles:true}))})()`); await delay(200)
    const before = await js(`document.querySelector('.assistant-composer').getBoundingClientRect().height`)
    await js(`(()=>{const s=document.querySelector('select[aria-label="消息发送方式"]');s.value='queue';s.dispatchEvent(new Event('change',{bubbles:true}))})()`); await delay()
    assert.equal(await js(`document.querySelector('.assistant-submit-group .assistant-send span').textContent`), '排队发送')
    assert.equal(await js(`document.querySelector('.assistant-composer').getBoundingClientRect().height`), before)
    main.focus(); main.webContents.focus()
    await js(`document.querySelector('select[aria-label="消息发送方式"]').focus()`); await key('Enter')
    assert.ok(await js(`document.querySelector('select[aria-label="消息发送方式"]').matches(':open')`))
    writeFileSync(join(dataDir, `assistant-send-menu-${theme}-${width}.png`), (await captureAssistantFrame(main)).toPNG())
    await key('Home'); await key('Enter')
    assert.equal(await js(`document.querySelector('.assistant-submit-group .assistant-send span').textContent`), '补充发送')
    assert.equal(await js(`document.querySelector('textarea[aria-label="发送给图零零"]').value`), '请保留原来的要求，再补充这一点')
    for (const split of [false, true]) {
      if (split) { await click('工作文件'); await delay(200) }
      assert.equal(await js(`(()=>{const c=document.querySelector('.assistant-composer'),s=document.querySelector('.assistant-submit-group').getBoundingClientRect(),w=document.querySelector('.assistant-workspace-scope').getBoundingClientRect(),m=document.querySelector('.assistant-model-picker').getBoundingClientRect();return c.scrollWidth>c.clientWidth || s.left<m.right || w.bottom>c.getBoundingClientRect().top || s.right>c.getBoundingClientRect().right || document.documentElement.scrollWidth>innerWidth})()`), false)
      writeFileSync(join(dataDir, `assistant-delivery-${theme}-${width}${split ? '-files' : ''}.png`), (await captureAssistantFrame(main)).toPNG())
      if (split) await click('工作文件')
    }
  }
  assert.equal(core.assistant.overview().queue?.length, 0)
  report.push('split send button: keyboard selection and change events preserve draft and composer height without submitting; light/dark at three sizes, with and without file sidebar')
  main.setContentSize(1320,900)
  await click('停止助手'); await waitFor(`document.querySelector('.assistant-turn-status.cancelled')`)
  mode = 'fail'; await fill('触发错误'); await click('发送消息'); await waitFor(`document.querySelector('.assistant-turn-status.failed')`)
  await click('复制诊断'); const diagnostic = await clipboard.readText(); assert.ok(diagnostic.includes('TooDesktop 诊断报告')); assert.ok(!diagnostic.includes('保留这条未发送的草稿'))
  report.push('resource waiting cancellation, failure, shared redacted diagnostic copy')
  await main.webContents.reload(); await delay(700); await click('图零零助手'); await waitFor(`document.querySelector('.assistant-history button')`)
  await click('把这张壁纸应用到主屏'); await waitFor(`document.querySelectorAll('.agent-tool-card').length===6`)
  report.push('renderer reload restores persisted Pi history and task receipts')
  mode = 'success'; await fill('长回复'); await click('发送消息')
  await waitFor(`(()=>{const s=document.querySelector('.assistant-scroll');return s.scrollHeight>s.clientHeight+300})()`)
  await js(`(()=>{const s=document.querySelector('.assistant-scroll');s.scrollTop=0;s.dispatchEvent(new Event('scroll'))})()`)
  await waitFor(`document.querySelector('.assistant-turn-status.completed')`)
  assert.equal(await js(`document.querySelector('.assistant-scroll').scrollTop`), 0)
  const composer = await js(`(()=>{const r=document.querySelector('.assistant-bottom').getBoundingClientRect();return {bottom:r.bottom,height:innerHeight}})()`)
  assert.ok(composer.bottom <= composer.height - 24)
  report.push('long streaming reply respects reading position; composer remains fixed')
  mode = 'foundation'; await click('新会话')
  await js(`(()=>{const d=new DataTransfer();d.items.add(new File(['预算 1200，实际 900。'],'预算说明.txt',{type:'text/plain'}));d.items.add(new File([${JSON.stringify('# 背景\n交付给项目负责人。')}],'项目背景.md',{type:'text/markdown'}));document.querySelector('.assistant-composer-wrap').dispatchEvent(new DragEvent('drop',{bubbles:true,dataTransfer:d}))})()`)
  await waitFor(`document.querySelectorAll('.assistant-composer .assistant-attachment').length===2 && !document.querySelector('.assistant-error')`)
  await fill('根据两份资料整理项目总结'); await click('发送消息')
  await waitFor(`!!document.querySelector('.assistant-question')`)
  assert.equal(await js(`document.querySelectorAll('.assistant-message.user .assistant-attachment').length`), 2)
  for (const theme of ['light', 'dark']) for (const [width, height] of [[1060,720], [1320,900], [1600,1000]]) {
    main.setContentSize(width,height)
    await js(`(()=>{const s=document.querySelector('select[aria-label="界面主题"]');s.value='${theme}';s.dispatchEvent(new Event('change',{bubbles:true}));document.querySelector('.assistant-question').scrollIntoView({block:'center'})})()`); await delay(200)
    assert.equal(await js(`document.documentElement.scrollWidth>innerWidth || document.querySelector('.assistant-scroll').scrollWidth>document.querySelector('.assistant-scroll').clientWidth`), false)
    assert.equal(await js(`document.querySelector('.appbar').getBoundingClientRect().height`), 44)
    assert.ok(await js(`document.querySelector('.assistant-bottom').getBoundingClientRect().bottom<=innerHeight-24`))
    writeFileSync(join(dataDir, `assistant-question-${theme}-${width}.png`), (await captureAssistantFrame(main)).toPNG())
  }
  main.setContentSize(1320,900)
  assert.equal(await js(`document.querySelectorAll('.assistant-workspace textarea').length`), 1)
  await click('项目负责人')
  await click('先写下一条')
  await fill('普通草稿独立保存')
  await click('返回回答问题')
  assert.equal(await js(`document.querySelector('textarea[aria-label="发送给图零零"]').value`), '项目负责人')
  await click('先写下一条')
  assert.equal(await js(`document.querySelector('textarea[aria-label="发送给图零零"]').value`), '普通草稿独立保存')
  await fill('接着列出下一步'); await click('发送消息'); await waitFor(`!!document.querySelector('.assistant-queue .queue-text')`)
  await js(`document.querySelector('.assistant-queue .queue-text').click()`); await delay()
  await js(`(()=>{const e=document.querySelector('textarea[aria-label="排队消息内容"]');Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(e,'接着列出下周行动');e.dispatchEvent(new Event('input',{bubbles:true}))})()`); await delay()
  await click('保存修改'); assert.ok(await js(`document.querySelector('.assistant-queue').textContent.includes('下周行动')`))
  await click('返回回答问题'); await click('回答并继续')
  await waitFor(`document.querySelector('.assistant-turn-status.completed') && !document.querySelector('.assistant-queue')`)
  assert.ok(await js(`document.querySelector('[data-tool="file_write"]').textContent.includes('项目总结.md')`))
  const foundationSession = core.assistant.overview().sessions.find(session => session.title === '根据两份资料整理项目总结')!
  const foundationView = await core.assistant.command({ type: 'assistant.open', sessionId: foundationSession.id }) as any
  assert.ok(foundationView.messages.some((message: any) => message.text === '接着列出下周行动'))
  assert.ok(foundationView.steps.every((step: any) => step.state === 'completed'))
  assert.ok(await js(`document.querySelector('.assistant-activity summary span')?.textContent.includes('已阅读 2 份资料')`))
  for (const theme of ['light', 'dark']) for (const [width, height] of [[1060,720], [1320,900], [1600,1000]]) {
    main.setContentSize(width,height)
    await js(`(()=>{const s=document.querySelector('select[aria-label="界面主题"]');s.value='${theme}';s.dispatchEvent(new Event('change',{bubbles:true}));document.querySelector('[data-tool="file_write"]').scrollIntoView({block:'center'})})()`); await delay(200)
    assert.ok(await js(`(()=>{const c=document.querySelector('.assistant-conversation'),user=c.querySelector('.assistant-message.user'),bubble=user.querySelector('.assistant-message-body'),input=document.querySelector('.assistant-composer');return bubble.getBoundingClientRect().width<c.getBoundingClientRect().width&&c.scrollWidth<=c.clientWidth&&input.getBoundingClientRect().bottom<=innerHeight-24&&!c.querySelector('.assistant-speaker')})()`))
    writeFileSync(join(dataDir, `assistant-files-${theme}-${width}.png`), (await captureAssistantFrame(main)).toPNG())
  }
  main.setContentSize(1320,900)
  const beforeFocus = await js(`document.querySelector('.assistant-message.assistant').getBoundingClientRect().height`)
  main.focus(); await delay()
  await js(`document.querySelector('.assistant-message.assistant button[aria-label="复制回复"]').focus()`)
  assert.equal(await js(`getComputedStyle(document.activeElement).opacity`), '1')
  await key('Enter')
  assert.ok((await clipboard.readText()).includes('项目总结已保存'))
  assert.equal(await js(`document.querySelector('.assistant-message.assistant').getBoundingClientRect().height`), beforeFocus)
  report.push('compact content-width user messages; six populated conversation captures; keyboard-accessible copy without layout shift; asset settings require explicit entry')
  await click('工作文件')
  await click('打开文件 项目总结.md')
  await waitFor(`!!document.querySelector('.assistant-document-content h1')`)
  assert.equal(await js(`document.querySelectorAll('.assistant-document-content table tbody tr').length`), 1)
  assert.ok(await js(`document.querySelector('.assistant-document-content').textContent.includes('节约 300')`))
  await fill('阅读成果时继续修改的草稿')
  for (const theme of ['light', 'dark']) for (const [width, height] of [[1060,720], [1320,900], [1600,1000]]) {
    main.setContentSize(width,height)
    await js(`(()=>{const s=document.querySelector('select[aria-label="界面主题"]');s.value='${theme}';s.dispatchEvent(new Event('change',{bubbles:true}))})()`); await delay(200)
    assert.ok(await js(`(()=>{const panel=document.querySelector('.assistant-files-panel'),chat=document.querySelector('.assistant-chat-pane'),input=document.querySelector('.assistant-composer');return panel.getBoundingClientRect().right<=innerWidth&&chat.getBoundingClientRect().right<=panel.getBoundingClientRect().left+1&&input.getBoundingClientRect().bottom<=innerHeight-24&&chat.scrollWidth<=chat.clientWidth&&panel.scrollWidth<=panel.clientWidth})()`))
    assert.equal(await js(`!!document.querySelector('dialog[open]')`), false)
    assert.equal(await js(`document.querySelector('textarea[aria-label="发送给图零零"]').value`), '阅读成果时继续修改的草稿')
    writeFileSync(join(dataDir, `assistant-document-${theme}-${width}.png`), (await captureAssistantFrame(main)).toPNG())
  }
  main.setContentSize(1320,900)
  await click('全部文件')
  await click('打开文件 预算说明.txt')
  await waitFor(`document.querySelector('.assistant-document-content')?.textContent.includes('预算 1200')`)
  await click('查看文件标签 项目总结.md 版本 1')
  await waitFor(`!!document.querySelector('.assistant-document-content h1')`)
  report.push('one composer preserves answer and ordinary drafts; modeless file panel at six sizes/themes; file tabs retain immutable version; chat remains writable during preview')
  await key('Escape'); await click('更多页面操作'); await click('搜索会话')
  await js(`(()=>{const e=document.querySelector('input[aria-label="搜索历史正文"]');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(e,'下周行动');e.dispatchEvent(new Event('input',{bubbles:true}))})()`); await delay()
  await click('搜索'); await waitFor(`document.querySelectorAll('.assistant-search-results>button').length===1`)
  await key('Escape')
  const countBeforeFork = core.assistant.overview().sessions.length
  await js(`document.querySelector('.assistant-message.user .assistant-message-actions button').click()`)
  await waitFor(`document.querySelector('.workspace-header-title')?.textContent.includes('分支') || document.querySelector('.appbar').textContent.includes('分支')`)
  assert.equal(core.assistant.overview().sessions.length, countBeforeFork + 1)
  assert.equal(await js(`document.querySelector('textarea[aria-label="发送给图零零"]').value`), '根据两份资料整理项目总结')
  await js(`(()=>{const d=new DataTransfer();d.items.add(new File([Uint8Array.from(atob('${assistantPDF().toString('base64')}'),c=>c.charCodeAt(0))],'双页验证.pdf',{type:'application/pdf'}));document.querySelector('.assistant-composer-wrap').dispatchEvent(new DragEvent('drop',{bubbles:true,dataTransfer:d}))})()`)
  await waitFor(`document.querySelector('.assistant-composer .assistant-attachment')?.textContent.includes('双页验证.pdf')`)
  await click('工作文件')
  await click('打开文件 双页验证.pdf')
  await waitFor(`document.querySelector('.assistant-document-content')?.textContent.includes('Budget 1200')`)
  await click('下一段'); await waitFor(`document.querySelector('.assistant-document-content')?.textContent.includes('Actual 900')`)
  await key('Escape')
  assert.ok(await js(`[...document.querySelectorAll('#workspace-actions button')].every(button=>button.getBoundingClientRect().height<=32 && button.getBoundingClientRect().width>=24)`))
  report.push('actual PDF imported and parsed by Electron worker; two-page preview; Markdown table rendered; fixed title-bar button bounds')
  report.push('two real file attachments through drag/drop; six question layouts; option answer resumes real Pi tools; edit/drain queue; file artifact and Markdown preview; history content search; user-message fork preserves original and restores editable text')
  await runAssistantModelUI(main, core.assistant, ai, dataDir, report,core)
  await runAssistantProjectUI(main, core.assistant, dataDir, report)
  ai.chat=async (_request,_signal,delta)=>{if(mode==='fail')throw new Error('连接中断，请重试或复制诊断');const text='已根据已有回执继续完成系统信息整理。';delta(text);return {text,calls:[],inputTokens:100,outputTokens:20}}
  mode='fail'; await click('新会话'); await fill('查看系统信息'); await click('发送消息'); await waitFor(`document.querySelector('.assistant-turn-status.failed')`)
  const failedTask=core.assistant.overview().tasks[0], terminalStep=randomUUID()
  const commandText='Get-ComputerInfo | Select-Object CsName, OsName, OsVersion, OsArchitecture, TotalPhysicalMemory, Cpu, LastBootUpTime | Format-List'
  core.assistant.store.createStep({id:terminalStep,taskId:failedTask.id,sessionId:failedTask.sessionId,tool:'powershell',label:'运行 PowerShell',state:'completed',startedAt:new Date().toISOString(),finishedAt:new Date().toISOString(),inputSummary:commandText,result:{version:1,text:'测试终端结果',payload:{kind:'terminal',tool:'powershell',command:commandText,output:'\x1b[32;1mCsName\x1b[0m : TEST-DESKTOP\n\x1b[32;1mOsName\x1b[0m : Windows 10 专业版\n'+('长输出测试：'+'内容'.repeat(80)+'\n').repeat(12)}}},'{}')
  await core.assistant.command({type:'assistant.rename',sessionId:failedTask.sessionId,title:'终端与重试验收'})
  await click('终端与重试验收')
  await waitFor(`document.querySelector('[data-step="${terminalStep}"]')`)
  for(const theme of ['light','dark'])for(const [width,height] of [[1060,720],[1320,900],[1600,1000]]){
    main.setContentSize(width,height);await js(`document.documentElement.dataset.theme='${theme}'`);await delay(100)
    assert.equal(await js(`document.querySelector('[data-step="${terminalStep}"] .agent-card-header').getAttribute('aria-expanded')`),'false')
    assert.ok(await js(`document.querySelector('[data-step="${terminalStep}"] .agent-command-preview').getBoundingClientRect().height>0`),'Collapsed command preview remains visible')
    writeFileSync(join(dataDir,`assistant-terminal-${theme}-${width}-collapsed.png`),(await captureAssistantFrame(main)).toPNG())
    await js(`document.querySelector('[data-step="${terminalStep}"] .agent-card-header').click()`)
    await delay(100)
    assert.ok(await js(`(()=>{const card=document.querySelector('[data-step="${terminalStep}"]'),h=card.querySelector('.agent-card-header'),s=h.querySelector('strong'),p=card.querySelector('pre');return s.getBoundingClientRect().height<30&&h.scrollWidth<=h.clientWidth+1&&card.scrollWidth<=card.clientWidth+1&&!p.textContent.includes(String.fromCharCode(27))&&!p.textContent.includes('[32;1m')&&p.scrollHeight>p.clientHeight&&document.documentElement.scrollWidth<=innerWidth})()`),'Terminal title/command stay bounded and historical ANSI is removed')
    writeFileSync(join(dataDir,`assistant-terminal-${theme}-${width}-expanded.png`),(await captureAssistantFrame(main)).toPNG())
    await js(`document.querySelector('[data-step="${terminalStep}"] .agent-card-header').click()`)
  }
  await fill('这条草稿需要保留');mode='success'
  await click('重试');await waitFor(`document.querySelector('.assistant-turn-status.completed')`)
  assert.equal(await js(`document.querySelector('textarea[aria-label="发送给图零零"]').value`),'这条草稿需要保留')
  assert.equal(core.assistant.overview().tasks[0].retryOf,failedTask.id)
  assert.equal(core.assistant.store.steps(failedTask.sessionId).length,1)
  const resumedTask=core.assistant.overview().tasks[0]
  await click('重新回答');await waitFor(`document.querySelector('.assistant-turn-status.completed')`)
  assert.equal(core.assistant.overview().tasks[0].retryOf,resumedTask.id)
  assert.equal(await js(`document.querySelector('textarea[aria-label="发送给图零零"]').value`),'这条草稿需要保留')
  report.push('terminal receipts light/dark at three sizes: compact header, bounded expanded command/output, historical ANSI stripped; actual retry command resumes failed Pi task, preserves draft and prior tool receipt')
  main.webContents.debugger.detach()
  await checkAssistantBrowser(main, core.assistant, ai, browser, dataDir, report)
  writeFileSync(join(dataDir, 'assistant-result.json'), JSON.stringify({ fixture: true, actualInference: false, checks: report }, null, 2))
}
