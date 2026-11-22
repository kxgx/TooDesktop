import { dialog, type BrowserWindow } from 'electron'
import { existsSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import assert from 'node:assert/strict'
import type { Application } from '../../../packages/core/application.ts'

const delay = (ms: number) => new Promise(resolve => setTimeout(resolve, ms))
export async function checkEventLibrary(main: BrowserWindow, core: Application, directory: string) {
  const js = (code: string) => main.webContents.executeJavaScript(code)
  const click = async (selector: string) => { await js(`document.querySelector(${JSON.stringify(selector)}).click()`); await delay(120) }
  const until = async (condition: () => boolean | Promise<boolean>) => { const start = Date.now(); while (!await condition()) { if (Date.now() - start > 15000) throw Error('Event library check timed out'); await delay(100) } }
  const text = async (label: string, value: string) => { await js(`(()=>{const e=document.querySelector('[aria-label=${JSON.stringify(label)}]');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(e,${JSON.stringify(value)});e.dispatchEvent(new Event('input',{bubbles:true}))})()`); await delay(30) }
  const capture = async (name: string) => { await js('document.fonts.ready.then(()=>true)'); writeFileSync(join(directory, `${name}.png`), (await main.webContents.capturePage()).toPNG()) }
  const count = core.store.drafts().length
  await click('.nav-item[title="演出编辑器"]')
  assert.equal(await js(`!!document.querySelector('.events-page')`), true)
  assert.equal(core.store.drafts().length, count, 'Module navigation never creates a draft')
  await click('[aria-label="新建演出"]')
  assert.equal(await js(`!!document.querySelector('.new-event-dialog')`), true)
  await text('新作品名称', '取消的新作品'); await click('[aria-label="关闭新建演出"]')
  assert.equal(core.store.drafts().length, count, 'Cancelling creation leaves no placeholder draft')
  await click('[aria-label="新建演出"]'); await text('新作品名称', '作品导航 A')
  await click('.new-event-dialog button[type="submit"]')
  await until(() => js(`!!document.querySelector('.sequence-workspace')`))
  const a = core.store.drafts().find(d => d.spec.name === '作品导航 A')!.spec.id
  await text('演出名称', '作品导航 A 已修改')
  await click('[title="作品与草稿"]')
  assert.equal(core.store.drafts().find(d => d.spec.id === a)!.spec.name, '作品导航 A 已修改', 'Switching flushes changes before leaving the editor')
  await click('[aria-label="新建演出"]'); await text('新作品名称', '作品导航 B')
  await click('.new-event-dialog button[type="submit"]')
  await until(() => js(`document.querySelector('.autosave')?.textContent==='已自动保存'`))
  const b = core.store.drafts().find(d => d.spec.name === '作品导航 B')!.spec.id
  assert.ok(await js(`document.querySelectorAll('.event-recent').length>=2`))
  await click(`[data-event-id="${a}"]`)
  assert.equal(await js(`document.querySelector('[aria-label="演出名称"]').value`), '作品导航 A 已修改')
  await click(`[data-event-id="${b}"]`)
  assert.equal(await js(`document.querySelector('[aria-label="演出名称"]').value`), '作品导航 B')
  await click('[title="作品与草稿"]'); await click('[data-view="published"]')
  const originalOpen = dialog.showOpenDialog, originalSave = dialog.showSaveDialog
  let archive = join(directory, 'published.toodesktop.zip')
  dialog.showSaveDialog = async () => ({ canceled: false, filePath: archive })
  dialog.showOpenDialog = async () => ({ canceled: false, filePaths: [archive] })
  try {
    const publishedCount = core.store.published().length
    await click('.event-row:first-child [aria-label^="导出作品"]')
    await until(() => existsSync(archive) && !core.eventPackages?.state)
    await click('[aria-label="导入作品包"]')
    await until(() => core.store.published().length === publishedCount + 1 && !core.eventPackages?.state)
    assert.equal(core.events.state.phase, 'idle', 'Import must never execute the imported script')
    assert.equal(await js(`document.querySelector('[data-view="published"]').getAttribute('aria-selected')`), 'true')
    await click('[data-view="drafts"]')
    archive = join(directory, 'draft.toodesktop.zip')
    const draftCount = core.store.drafts().length
    await click('[aria-label="导出草稿 作品导航 A 已修改"]')
    await until(() => existsSync(archive) && !core.eventPackages?.state)
    await click('[aria-label="导入作品包"]')
    await until(() => core.store.drafts().length === draftCount + 1 && !core.eventPackages?.state)
    assert.equal(core.store.published().length, publishedCount + 1, 'Draft import stays unpublished')
    assert.equal(await js(`document.querySelector('[data-view="drafts"]').getAttribute('aria-selected')`), 'true')
    archive = join(directory, 'broken.zip'); writeFileSync(archive, 'not a zip')
    await click('[aria-label="导入作品包"]')
    await until(() => js(`!!document.querySelector('.toast.diagnostic')`))
    assert.ok(await js(`document.querySelector('.toast.diagnostic').textContent.includes('复制诊断')`))
    await click('.toast [aria-label="关闭提示"]')
    const layouts = []
    for (const mode of ['light', 'dark']) {
      await js(`(()=>{const e=document.querySelector('[aria-label="界面主题"]');Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,'value').set.call(e,${JSON.stringify(mode)});e.dispatchEvent(new Event('change',{bubbles:true}))})()`)
      for (const [width, height] of [[1060, 720], [1320, 900], [1600, 1000]]) {
        main.setContentSize(width, height); await delay(100)
        for (const view of ['published', 'drafts']) {
          await click(`[data-view="${view}"]`)
          const geometry = await js(`(()=>{const rect=selector=>{const r=document.querySelector(selector).getBoundingClientRect();return [r.x,r.y,r.width,r.height]};return {header:rect('.appbar'),sidebar:rect('.studio-sidebar'),footer:rect('.app-footer'),overflow:document.querySelector('.workspace').scrollWidth>document.querySelector('.workspace').clientWidth,buttons:[...document.querySelectorAll('.event-actions button,.draft-row>div button')].every(b=>{const r=b.getBoundingClientRect();return r.right<=innerWidth&&r.left>=0&&r.width>0})}})()`)
          assert.equal(geometry.overflow, false); assert.equal(geometry.buttons, true); assert.equal(geometry.header[3], 44); assert.equal(geometry.footer[3], 24)
          layouts.push({ mode, width, height, view, geometry }); await capture(`event-library-${view}-${mode}-${width}`)
        }
      }
      main.setContentSize(1060, 720); await click('[aria-label="新建演出"]'); await capture(`new-event-${mode}`); await click('[aria-label="关闭新建演出"]')
    }
    writeFileSync(join(directory, 'event-library-result.json'), JSON.stringify({ checks: ['module navigation does not create drafts', 'cancel creation', 'flush before switching', 'multiple sidebar entries', 'published and draft ZIP roundtrip with real media probe', 'import never executes', 'diagnostics on invalid ZIP', 'light/dark three sizes'], layouts }, null, 2))
  } finally { dialog.showOpenDialog = originalOpen; dialog.showSaveDialog = originalSave }
  main.setSize(1320, 900)
}
