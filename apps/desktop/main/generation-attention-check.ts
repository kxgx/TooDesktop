import assert from 'node:assert/strict'
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { BrowserWindow } from 'electron'
import type { Application } from '../../../packages/core/application.ts'
import type { GenerationBackend } from '../../../packages/generation/backend.ts'
import { GenerationService } from '../../../packages/generation/service.ts'
import { createGenerationProject } from '../../../packages/generation/project.ts'

// Disposable UI fixture only. No model/runtime invocation and no normal user data.
export async function runGenerationAttentionCheck(main: BrowserWindow, core: Application, directory: string) {
  const original = core.generation
  let now = Date.now(), signal!: AbortSignal, release!: () => void, progress!: Parameters<GenerationBackend['run']>[2]
  const backend: GenerationBackend = {
    async status() { return { status: 'ready', label: '提醒验证 · 未执行推理', detail: '', endpoint: 'http://127.0.0.1:8189', packages: [{ id: 'fixture', name: 'fixture', version: '1', model: 'MiniMax-H3', variants: ['fl2va'], active: true }] } },
    async activate() { return this.status() },
    async run(_id, _input, report, abort) { signal = abort; progress = report; report({ progress: 0.2, stage: '界面验证 · 未执行推理' }); await new Promise<void>(resolve => { release = resolve }); abort.throwIfAborted(); throw Error('Fixture has no generated output') },
    async close() {}
  }
  const changed = () => main.webContents.send('too:event', { type: 'snapshot', snapshot: core.snapshot() })
  const fixture = new GenerationService(core.store, backend, changed, async () => { throw Error('Fixture does not import media') }, undefined, undefined, undefined, undefined, () => now)
  core.generation = fixture
  const js = (code: string) => main.webContents.executeJavaScript(code)
  const delay = (ms: number) => new Promise(resolve => setTimeout(resolve, ms))
  async function waitFor(predicate: () => boolean) { for (let i = 0; i < 70; i++) { if (predicate()) return; await delay(100) } throw Error('Reminder fixture did not settle') }
  async function click(text: string) { await js(`Array.from(document.querySelectorAll('.generation-attention button')).find(button=>button.textContent.includes(${JSON.stringify(text)})).click()`); await delay(100) }
  try {
    const project = createGenerationProject(); project.name = '卡住提醒验证 · 未执行推理'
    const generator = project.nodes.find(node => node.kind === 'h3-generate')!; generator.prompt = 'fixture only'
    const job = await fixture.submit(project, generator.id)
    await waitFor(() => !!signal)
    now += 600_000; await waitFor(() => !!fixture.snapshot().attention); await delay(150)
    assert.equal(signal.aborted, false)
    assert.equal(await js(`!!document.querySelector('.generation-attention [role="alert"]')`), true)
    const baseLayout = await js(`['.appbar','.studio-sidebar','.generation-stage'].map(s=>{const r=document.querySelector(s).getBoundingClientRect();return [r.x,r.y,r.width,r.height]})`)
    await click('继续等待'); assert.equal(fixture.snapshot().attention, undefined)
    assert.deepEqual(await js(`['.appbar','.studio-sidebar','.generation-stage'].map(s=>{const r=document.querySelector(s).getBoundingClientRect();return [r.x,r.y,r.width,r.height]})`), baseLayout)
    now += 600_000; await waitFor(() => !!fixture.snapshot().attention); await delay(100)
    for (const theme of ['light', 'dark']) for (const [width, height] of [[1060,720],[1320,900],[1600,1000]]) {
      main.setSize(width, height)
      await js(`(()=>{const e=document.querySelector('[aria-label="界面主题"]');Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,'value').set.call(e,${JSON.stringify(theme)});e.dispatchEvent(new Event('change',{bubbles:true}))})()`)
      await delay(180)
      assert.equal(await js(`(()=>{const e=document.querySelector('.generation-attention'),r=e.getBoundingClientRect();return r.right<=innerWidth&&r.bottom<=innerHeight&&e.scrollWidth<=e.clientWidth})()`), true)
      writeFileSync(join(directory, `generation-attention-${theme}-${width}.png`), (await main.webContents.capturePage()).toPNG())
    }
    await js(`document.querySelector('.generation-attention button').focus()`)
    main.webContents.sendInputEvent({ type: 'keyDown', keyCode: 'Tab' }); main.webContents.sendInputEvent({ type: 'keyUp', keyCode: 'Tab' }); await delay(80)
    assert.equal(await js(`document.activeElement.textContent.includes('取消任务')`), true)
    progress({ progress: 0.2, stage: '界面验证 · 未执行推理', activity: true }); await delay(150)
    assert.equal(await js(`!!document.querySelector('.generation-attention')`), false)
    progress({ progress: 0.2, stage: '界面验证 · 未执行推理', statusUnavailable: true }); await delay(150)
    assert.equal(await js(`document.querySelector('.generation-attention').textContent.includes('暂时无法确认生成状态')`), true)
    await click('取消任务'); assert.equal(signal.aborted, true)
    assert.equal(core.store.generationJobs().find(item => item.id === job.id)?.state, 'cancelling')
    release(); await waitFor(() => core.store.generationJobs().find(item => item.id === job.id)?.state === 'cancelled')
    assert.equal(await js(`!!document.querySelector('.generation-attention')`), false)
  } finally {
    release?.(); await fixture.close(); core.generation = original; changed()
  }
}
