import { captureAssistantFrame } from './assistant-capture.ts'
import type { BrowserWindow } from 'electron'
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import assert from 'node:assert/strict'
import type { AgentService } from '../../../packages/agent/service.ts'

export async function runAssistantProjectUI(main: BrowserWindow, agent: AgentService, dataDir: string, report: string[]) {
  const delay = (ms = 130) => new Promise(resolve => setTimeout(resolve, ms))
  const js = <T = any>(code: string): Promise<T> => main.webContents.executeJavaScript(code)
  const click = async (label: string) => { await js(`(()=>{const b=[...(document.querySelector('dialog[open]')||document).querySelectorAll('button')].find(el=>el.getClientRects().length&&(el.getAttribute('aria-label')===${JSON.stringify(label)}||el.textContent.trim()===${JSON.stringify(label)}));if(!b||b.disabled)throw Error('Missing '+${JSON.stringify(label)});b.click()})()`); await delay() }
  const fill = async (label: string, value: string, tag = 'input') => { await js(`(()=>{const e=document.querySelector('${tag}[aria-label="${label}"]');Object.getOwnPropertyDescriptor(${tag === 'select' ? 'HTMLSelectElement' : tag === 'textarea' ? 'HTMLTextAreaElement' : 'HTMLInputElement'}.prototype,'value').set.call(e,${JSON.stringify(value)});e.dispatchEvent(new Event('${tag === 'select' ? 'change' : 'input'}',{bubbles:true}))})()`); await delay() }
  const wait = async (test: () => boolean) => { for (let i = 0; i < 100; i++) { if (test()) return; await delay(80) }; throw Error('workspace UI wait') }
  await wait(() => agent.overview().tasks.every(task => ['completed', 'failed', 'cancelled', 'interrupted'].includes(task.phase)))
  assert.deepEqual(await js(`[...document.querySelectorAll('.studio-sidebar-bottom>button')].map(button=>button.querySelector('span').textContent)`),['任务中心','设置'])
  assert.equal(await js(`[...document.querySelectorAll('.assistant-navigation>button')].some(button=>['Skills 与扩展','归档会话','助手设置'].includes(button.textContent.trim()))`),false)
  await click('设置'); await click('Skills 与扩展')
  assert.ok(await js(`!!document.querySelector('.assistant-pi-resources')`)); await click('关闭助手能力')
  await click('运行与诊断'); assert.ok(await js(`!!document.querySelector('.health-panel')`)); await click('关闭运行状态')
  await fill('工作区名称', '图零零运营 · 验收'); await click('创建托管工作区')
  await wait(() => !!agent.overview().workspaces?.length)
  const workspace = agent.overview().workspaces![0], binding = await agent.workspaces.binding(workspace.id)
  await agent.workspaces.write(binding, '资料/本周计划.md', '# 本周计划\n\n预算 1300 元，实际 900 元，剩余 400 元。\n\n周一整理素材，周三检查发布稿。')
  await fill('工作区长期要求', '使用中文，汇总必须引用文件来源。', 'textarea'); await click('保存工作区')
  assert.equal(agent.store.workspace(workspace.id).instructions, '使用中文，汇总必须引用文件来源。')
  for (const theme of ['light', 'dark']) for (const [width, height] of [[1060,720], [1320,900], [1600,1000]]) {
    main.setContentSize(width, height); await fill('界面主题', theme, 'select')
    assert.ok(await js(`(()=>{const e=document.querySelector('.assistant-settings-page'),r=e.getBoundingClientRect();return r.right<=innerWidth&&r.bottom<=innerHeight&&e.scrollWidth<=e.clientWidth&&!document.querySelector('dialog[open]')})()`))
    writeFileSync(join(dataDir, `assistant-workspaces-${theme}-${width}.png`), (await captureAssistantFrame(main)).toPNG())
  }
  await click('查看文件'); await fill('当前工作区', workspace.id, 'select')
  const projectSession = agent.overview().sessions.find(item => item.workspaceId === workspace.id)!
  projectSession.title = '编写网页版俄罗斯方块并启动预览'
  await agent.command({type:'assistant.rename',sessionId:projectSession.id,title:projectSession.title}); await delay()
  for (const theme of ['light','dark']) for (const [width,height] of [[1060,720],[1320,900],[1600,1000]]) {
    main.setContentSize(width,height); await fill('界面主题',theme,'select')
    main.webContents.sendInputEvent({type:'mouseMove',x:width-20,y:height-40}); await delay()
    const before = await js(`(()=>{const row=document.querySelector('.assistant-project-sessions .assistant-session-row.active'),b=row.querySelector(':scope>button'),t=b.querySelector('span');return {row:row.getBoundingClientRect().toJSON(),button:b.getBoundingClientRect().toJSON(),text:t.getBoundingClientRect().toJSON(),background:getComputedStyle(b).backgroundColor}})()`)
    assert.equal(before.row.width,before.button.width,'Selection background must cover the entire row including actions')
    assert.equal(before.background,'rgba(0, 0, 0, 0)')
    main.webContents.sendInputEvent({type:'mouseMove',x:Math.round(before.row.right-16),y:Math.round(before.row.y+17)}); await delay()
    const after = await js(`(()=>{const row=document.querySelector('.assistant-project-sessions .assistant-session-row.active');return {text:row.querySelector(':scope>button>span').getBoundingClientRect().toJSON(),opacity:getComputedStyle(row.querySelector('.header-more')).opacity}})()`)
    assert.equal(after.text.width,before.text.width,'Hover actions must not move or shrink the title'); assert.equal(after.opacity,'1')
    writeFileSync(join(dataDir,`assistant-session-row-${theme}-${width}.png`),(await captureAssistantFrame(main)).toPNG())
  }
  assert.ok(await js(`document.querySelector('.assistant-project-group .assistant-history button.active')?.textContent.includes(${JSON.stringify(projectSession.title)})`))
  assert.ok(await js(`![...document.querySelectorAll('.assistant-recent-sessions button')].some(b=>b.title===${JSON.stringify(projectSession.title)})`))
  await fill('发送给图零零', '这个会话还没发送的要求', 'textarea')
  await click(workspace.name)
  assert.equal(await js(`document.querySelector('textarea[aria-label="发送给图零零"]').value`), '这个会话还没发送的要求')
  assert.ok(await js(`document.querySelector('.assistant-project-sessions').hidden`))
  await click(workspace.name)
  await click(`在项目 ${workspace.name} 中新建会话`)
  assert.equal(await js(`document.querySelector('select[aria-label="当前工作区"]').value`), workspace.id)
  await fill('发送给图零零', '项目专用的新会话草稿', 'textarea')
  await click('新建临时会话')
  assert.equal(await js(`document.querySelector('select[aria-label="当前工作区"]').value`), '')
  assert.notEqual(await js(`document.querySelector('textarea[aria-label="发送给图零零"]').value`), '项目专用的新会话草稿')
  await click(`在项目 ${workspace.name} 中新建会话`)
  assert.equal(await js(`document.querySelector('textarea[aria-label="发送给图零零"]').value`), '项目专用的新会话草稿')
  await click(projectSession.title)
  assert.equal(await js(`document.querySelector('textarea[aria-label="发送给图零零"]').value`), '这个会话还没发送的要求')
  report.push('project tree contains owned sessions once; folding does not navigate or clear draft; project new-chat scope and temporary/project draft isolation verified')
  await click('查看文件'); await click('资料'); await click('资料/本周计划.md')
  assert.ok(await js(`document.querySelector('.assistant-project-text')?.textContent.includes('400')`))
  for (const theme of ['light', 'dark']) for (const [width, height] of [[1060,720], [1320,900], [1600,1000]]) {
    main.setContentSize(width, height); await fill('界面主题', theme, 'select')
    assert.ok(await js(`(()=>{const a=document.querySelector('.assistant-project-files'),b=document.querySelector('.assistant-chat-pane');return a.getBoundingClientRect().right<=innerWidth&&a.scrollWidth<=a.clientWidth&&b.scrollWidth<=b.clientWidth})()`))
    writeFileSync(join(dataDir, `assistant-project-files-${theme}-${width}.png`), (await captureAssistantFrame(main)).toPNG())
  }
  await click('关闭工作区文件'); await click('设置'); await click('工具')
  for (const theme of ['light', 'dark']) { await fill('界面主题', theme, 'select'); writeFileSync(join(dataDir, `assistant-tools-settings-${theme}.png`), (await captureAssistantFrame(main)).toPNG()) }
  await click('返回对话'); await click('更多页面操作'); await click('重命名会话')
  for (const theme of ['light', 'dark']) { await fill('界面主题', theme, 'select'); writeFileSync(join(dataDir, `assistant-rename-${theme}.png`), (await captureAssistantFrame(main)).toPNG()) }
  await click('取消'); await click('添加参考'); assert.equal(await js(`!!document.querySelector('dialog[open]')`), false)
  writeFileSync(join(dataDir, 'assistant-reference-menu.png'), (await captureAssistantFrame(main)).toPNG())
  await click('引用当前桌面状态')
  // Project edit receipt uses a real file edit; only the conversation is an explicit UI fixture.
  const session = agent.overview().sessions.find(item => item.workspaceId === workspace.id)!
  const source = await agent.workspaces.read(binding, '资料/本周计划.md')
  const change = await agent.workspaces.write(binding, source.path, '', source.version, { oldText: '周三检查发布稿', newText: '周四检查发布稿' })
  const taskId = 'project-ui-' + Date.now(), now = new Date().toISOString()
  agent.store.createStep({ id: taskId, taskId, sessionId: session.id, tool: 'workspace_edit', state: 'completed', label: '编辑工作区文件', startedAt: now, finishedAt: now, result: { version: 1, text: '实际工作区文件编辑回执 · 界面夹具', payload: { kind: 'workspace', ...change } } }, '{}')
  await agent.command({ type: 'assistant.rename', sessionId: session.id, title: session.title })
  // Reopen to load the durable receipt into the current projection.
  await click('新会话'); await click(session.title)
  assert.ok(await js(`document.querySelector('.assistant-workspace-diff')?.textContent.includes('周四')`))
  for (const theme of ['light', 'dark']) { await fill('界面主题', theme, 'select'); writeFileSync(join(dataDir, `assistant-file-diff-${theme}.png`), (await captureAssistantFrame(main)).toPNG()) }
  report.push('workspace created through real renderer IPC; persistent instructions; session bound to workspace; actual file read in adjacent panel; six light/dark workspace settings and file layouts; tools/settings, short rename, nonmodal reference menu')
  await click('更多页面操作'); await click('会话与上下文')
  for (const theme of ['light', 'dark']) for (const [width,height] of [[1060,720],[1320,900],[1600,1000]]) {
    main.setContentSize(width,height); await js(`document.documentElement.dataset.theme=${JSON.stringify(theme)}`); await delay()
    assert.ok(await js(`(()=>{const e=document.querySelector('.assistant-pi-dialog'),r=e.getBoundingClientRect();return r.top>=44&&r.bottom<=innerHeight-24&&e.scrollWidth<=e.clientWidth})()`))
    writeFileSync(join(dataDir,`assistant-pi-session-${theme}-${width}.png`),(await captureAssistantFrame(main)).toPNG())
  }
  await click('Skills 与扩展'); await fill('Pi 资源名称','ui-check'); await fill('Pi 资源内容','---\nname: ui-check\ndescription: 界面验收\n---\n总结资料时标注来源。','textarea'); await click('保存')
  assert.ok(await js(`document.querySelector('.assistant-pi-resources aside')?.textContent.includes('ui-check')`))
  for (const theme of ['light','dark']) for (const [width,height] of [[1060,720],[1320,900],[1600,1000]]) {
    main.setContentSize(width,height); await js(`document.documentElement.dataset.theme=${JSON.stringify(theme)}`); await delay()
    assert.ok(await js(`(()=>{const e=document.querySelector('.assistant-pi-resources');return e.scrollWidth<=e.clientWidth})()`))
    writeFileSync(join(dataDir,`assistant-pi-resources-${theme}-${width}.png`),(await captureAssistantFrame(main)).toPNG())
  }
  await click('关闭助手能力')
  await click(`会话操作 ${session.title}`)
  assert.ok(await js(`(()=>{const m=document.querySelector('.assistant-session-row [role=menu]'),r=m.getBoundingClientRect();return r.top>=44&&r.bottom<innerHeight-24&&r.left>=0&&r.right<innerWidth})()`))
  writeFileSync(join(dataDir,'assistant-sidebar-actions.png'),(await captureAssistantFrame(main)).toPNG())
  await click('归档'); assert.ok(agent.store.sessions(true).some(item=>item.id===session.id))
  await click('设置'); await click('归档会话'); assert.ok(await js(`document.querySelector('.assistant-settings-content')?.textContent.includes(${JSON.stringify(session.title)})`))
  await click('恢复会话'); assert.ok(agent.store.sessions().some(item=>item.id===session.id))
  await click('返回对话')
  const temporary=await agent.command({type:'assistant.create'}) as {id:string}
  await agent.command({type:'assistant.rename',sessionId:temporary.id,title:'会话目录验收'})
  await agent.command({type:'assistant.pi.directory',sessionId:temporary.id,action:'list',path:''})
  writeFileSync(join(dataDir,'assistant-ui','workspaces',temporary.id,'命令结果.txt'),'命令生成的文件也能在界面找到。')
  await click('会话目录验收'); await click('工作文件'); await click('浏览目录'); await click('命令结果.txt')
  assert.ok(await js(`document.querySelector('.assistant-project-text')?.textContent.includes('命令生成的文件也能在界面找到')`))
  writeFileSync(join(dataDir,'assistant-pi-directory.png'),(await captureAssistantFrame(main)).toPNG())
  await click('关闭工作区文件')
  report.push('Pi session/resource dialogs at six sizes/themes; real resource save; anchored per-session menu; archive and restore through Settings via IPC; sidebar bottom has only Tasks and Settings, Skills and diagnostics remain accessible')
  report.push('temporary-session directory browser finds and reads an actual unregistered file through renderer IPC')
}
