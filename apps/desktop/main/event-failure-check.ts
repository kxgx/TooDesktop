import assert from 'node:assert/strict'
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { BrowserWindow } from 'electron'
import type { Application } from '../../../packages/core/application.ts'
import type { Snapshot } from '../../../packages/contracts/index.ts'

const delay = (ms: number) => new Promise(resolve => setTimeout(resolve, ms))

// Renderer-only failure fixtures in the disposable editor check. Never run an event
// or touch real desktop input to reproduce an error presentation regression.
export async function checkEventFailure(main: BrowserWindow, core: Application, directory: string) {
  const js = (code: string) => main.webContents.executeJavaScript(code)
  const originalTheme = await js(`document.querySelector('[aria-label="界面主题"]').value`)
  const originalSize = main.getContentSize()
  const message = '框选起点覆盖了当前桌面图标，请从空白处重新录制鼠标操作。'.repeat(12)
  const send = (event: Snapshot['event']) => main.webContents.send('too:event', { type: 'snapshot', snapshot: { ...core.snapshot(), event } })
  const visible = () => js(`!!document.querySelector('.event-failure-status')`)
  const layout = () => js(`['.appbar','.sequence-workspace','.sequence-timeline','.app-footer'].map(selector=>{const r=document.querySelector(selector).getBoundingClientRect();return [r.x,r.y,r.width,r.height]})`)
  async function click(selector: string) {
    await js(`document.querySelector(${JSON.stringify(selector)}).click()`); await delay(60)
  }
  async function theme(value: string) {
    await js(`(()=>{const e=document.querySelector('[aria-label="界面主题"]');Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,'value').set.call(e,${JSON.stringify(value)});e.dispatchEvent(new Event('change',{bubbles:true}))})()`)
    await delay(60)
  }
  const geometries = []
  try {
    for (const mode of ['light', 'dark']) {
      await theme(mode)
      for (const [width, height] of [[1060, 720], [1320, 900], [1600, 1000]]) {
        main.setContentSize(width, height)
        send({ phase: 'idle' }); await delay(80)
        const before = await layout()
        send({ phase: 'failed', error: message }); await delay(80)
        assert.equal(await visible(), true)
        assert.deepEqual(await layout(), before, 'Failure must not shift any editing panel')
        const geometry = await js(`(()=>{
          const e=document.querySelector('.event-failure-status'),r=e.getBoundingClientRect(),text=e.querySelector('[role=alert]'),buttons=[...e.querySelectorAll('button')];
          return {height:r.height,bottom:r.bottom,screen:innerHeight,clipped:text.scrollWidth>text.clientWidth,fullText:text.textContent,oldOverlay:!!document.querySelector('.error-banner'),controlsInside:buttons.every(b=>{const x=b.getBoundingClientRect();return x.left>=r.left&&x.right<=r.right&&x.top>=r.top&&x.bottom<=r.bottom})}
        })()`)
        assert.equal(geometry.height, 24)
        assert.equal(geometry.bottom, geometry.screen)
        assert.equal(geometry.clipped, true, 'Long error text should truncate before the controls')
        assert.ok(geometry.fullText.includes(message))
        assert.equal(geometry.oldOverlay, false)
        assert.equal(geometry.controlsInside, true)
        geometries.push({ mode, width, height, ...geometry })
        writeFileSync(join(directory, `event-failure-${mode}-${width}.png`), (await main.webContents.capturePage()).toPNG())
        if (width === 1060) {
          await click('.event-failure-status>button:first-of-type')
          assert.equal(await js(`document.querySelector('.event-failure-detail p').textContent`), message)
          assert.ok(await js(`document.querySelector('.diagnostic-actions').textContent.includes('复制诊断信息')`))
          await click('[aria-label="关闭运行状态"]')
          main.focus(); main.webContents.focus()
          await js(`document.querySelector('[aria-label="关闭演出错误提示"]').focus()`)
          assert.equal(await js(`document.activeElement.getAttribute('aria-label')`), '关闭演出错误提示')
          main.webContents.sendInputEvent({ type: 'keyDown', keyCode: 'Enter' })
          main.webContents.sendInputEvent({ type: 'char', keyCode: '\r' })
          main.webContents.sendInputEvent({ type: 'keyUp', keyCode: 'Enter' })
          await delay(80); assert.equal(await visible(), false, 'Keyboard activation dismisses the error')
          send({ phase: 'failed', error: message }); await delay(80)
          assert.equal(await visible(), false, 'Identical background snapshots must not reopen a dismissed error')
          await click('.status-button')
          assert.equal(await js(`document.querySelector('.event-failure-detail p').textContent`), message, 'Dismissal preserves the full error in diagnostics')
          await click('[aria-label="关闭运行状态"]')
          // No delay between these messages: test batched React updates as well.
          send({ phase: 'preparing' }); send({ phase: 'failed', error: message }); await delay(80)
          assert.equal(await visible(), true, 'A new attempt with the same failure must be announced')
          await click('[aria-label="关闭演出错误提示"]')
          send({ phase: 'failed', error: '另一个演出错误' }); await delay(80)
          assert.equal(await visible(), true, 'A changed failure is not hidden by earlier dismissal')
        }
        await click('[aria-label="关闭演出错误提示"]')
        assert.equal(await visible(), false)
        assert.deepEqual(await layout(), before)
      }
    }
    writeFileSync(join(directory, 'event-failure-result.json'), JSON.stringify({ checks: ['no editor obstruction', 'fixed footer in six theme/size combinations', 'long error preserves controls', 'mouse and keyboard dismissal', 'same snapshot stays dismissed', 'new failure reappears', 'diagnostic detail retained'], geometries }, null, 2))
  } finally {
    send(core.snapshot().event)
    await theme(originalTheme)
    main.setContentSize(originalSize[0], originalSize[1])
  }
}
