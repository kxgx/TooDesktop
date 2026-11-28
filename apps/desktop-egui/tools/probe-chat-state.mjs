// 探针：打印 tuling clips / settings / state 摘要（决定示例对话数据种子方式）。
import { chromium } from 'playwright-core'
const browser = await chromium.connectOverCDP('http://127.0.0.1:9334')
let page
for (const p of browser.contexts().flatMap(c => c.pages())) if (await p.evaluate(() => window.too?.surface?.().then(s => s.kind)).catch(() => '') === 'main') page = p
if (!page) { console.error('no main window'); process.exit(1) }
const out = await page.evaluate(async () => {
  const clips = await window.too.tuling({ type: 'clips' }).catch(e => ({ ok: false, error: String(e) }))
  return {
    clipsOk: clips.ok,
    idle: (clips.clips?.idle || []).map(c => ({ id: c.id, url: (c.url || '').slice(-60) })),
    sleep: clips.clips?.sleep ? { id: clips.clips.sleep.id } : null,
    wake: clips.clips?.wake ? { id: clips.clips.wake.id } : null,
    actions: (clips.clips?.actions || []).map(a => ({ id: a.id, label: a.label })),
    keywords: (clips.clips?.keywords || []).map(k => ({ id: k.id, keywords: k.keywords, reply: k.reply })),
    expressions: (clips.clips?.expressions || []).map(e => ({ id: e.id, clipId: e.clipId })),
    portrait: clips.clips?.portrait ? String(clips.clips.portrait).slice(0, 120) : null,
    state: clips.state ? {
      phase: clips.state.phase, listening: clips.state.listening,
      messages: clips.state.messages, memory: clips.state.memory,
      settings: clips.state.settings, character: clips.state.character,
      notice: clips.state.notice, error: clips.state.error, cue: clips.state.cue,
    } : null,
  }
})
console.log(JSON.stringify(out, null, 2))
await browser.close().catch(() => {})
