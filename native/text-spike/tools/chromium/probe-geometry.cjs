// Read-only geometry probe for the running TooDesktop Electron app.
// Connects over CDP, measures per-character Range rects for the reference text
// samples, and prints JSON. Does not modify page state.
const path = require('node:path')
const repo = path.resolve(__dirname, '../../../..')
const { chromium } = require(path.join(repo, 'node_modules', 'playwright-core'))

const port = process.env.TOO_CDP_PORT || '9334'

async function main() {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`)
  let page
  for (const ctx of browser.contexts()) {
    for (const p of ctx.pages()) {
      const isMain = await p
        .evaluate(() => window.too?.surface?.().then((s) => s.kind).catch(() => ''))
        .catch(() => '')
      if (isMain === 'main') page = p
    }
  }
  if (!page) throw new Error('main page not found')
  const out = await page.evaluate(() => {
    const q = (s) => document.querySelector(s)
    const rect = (el) => {
      if (!el) return null
      const r = el.getBoundingClientRect()
      return { x: r.x, y: r.y, w: r.width, h: r.height }
    }
    const style = (el, props) => {
      if (!el) return null
      const cs = getComputedStyle(el)
      return Object.fromEntries(props.map((p) => [p, cs[p]]))
    }
    const chars = (el) => {
      if (!el) return null
      const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT)
      const out = []
      for (let tn = walker.nextNode(); tn; tn = walker.nextNode()) {
        for (let i = 0; i < tn.data.length; i++) {
          if (!tn.data[i].trim()) continue
          const range = document.createRange()
          range.setStart(tn, i)
          range.setEnd(tn, i + 1)
          const rs = [...range.getClientRects()].map((r) => ({
            x: r.x,
            y: r.y,
            w: r.width,
            h: r.height,
          }))
          out.push({ ch: tn.data[i], rects: rs })
        }
      }
      return out
    }
    const mic = q('.tuling-mic') || q('.tuling-dock .tuling-mic')
    const times = [...document.querySelectorAll('.tuling-time')]
    const h2 = q('.tuling-chat-header h2') || q('.tuling-who h2') || q('h2')
    return {
      dpr: devicePixelRatio,
      viewport: [innerWidth, innerHeight],
      mic: {
        text: mic?.innerText,
        rect: rect(mic),
        style: mic
          ? style(mic, [
              'fontSize',
              'fontWeight',
              'lineHeight',
              'color',
              'backgroundColor',
              'paddingLeft',
              'paddingRight',
              'gap',
              'opacity',
            ])
          : null,
        chars: chars(mic),
        html: mic?.outerHTML?.slice(0, 800),
      },
      time: times.slice(0, 2).map((el) => ({
        text: el.innerText,
        rect: rect(el),
        style: style(el, ['fontSize', 'fontWeight', 'lineHeight', 'color']),
        chars: chars(el),
      })),
      h2: {
        text: h2?.innerText,
        rect: rect(h2),
        style: h2 ? style(h2, ['fontSize', 'fontWeight', 'lineHeight', 'color']) : null,
        chars: chars(h2),
      },
    }
  })
  console.log(JSON.stringify(out, null, 2))
  await browser.close()
}

main().catch((err) => {
  console.error(err)
  process.exit(1)
})
