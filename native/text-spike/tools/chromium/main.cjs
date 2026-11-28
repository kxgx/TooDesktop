// Minimal Electron 44 / Chromium 152 screenshot harness for the text spike.
//
// Usage (from native/text-spike/tools/chromium):
//   <electron.exe> main.js [--software] [--out <file.png>]
//
// It loads index.html with the real Electron webfont, captures the page with
// the CDP `Page.captureScreenshot` call that Playwright uses, and writes the
// PNG plus the resolved Chromium version / DPR / text geometry.
const { app, BrowserWindow } = require('electron')
const fs = require('node:fs')
const path = require('node:path')

const software = process.argv.includes('--software')
const outArg = process.argv.indexOf('--out')
const outFile = outArg >= 0 ? process.argv[outArg + 1] : path.join(__dirname, 'chromium-shot.png')

const repo = path.resolve(__dirname, '../../../..')
const fontPath = path.join(repo, 'apps', 'desktop', 'renderer', 'src', 'fonts', 'TooDesktopSans.woff2')
const fontUrl = 'file:///' + fontPath.replace(/\\/g, '/').replace(/ /g, '%20')

app.commandLine.appendSwitch('force-device-scale-factor', '1.25')
app.commandLine.appendSwitch('force-color-profile', 'srgb')
if (software) app.disableHardwareAcceleration()

app.whenReady().then(async () => {
  console.log('ready; software=' + software)
  const win = new BrowserWindow({
    width: 1600,
    height: 1000,
    useContentSize: true,
    show: true,
    backgroundColor: '#242427',
    webPreferences: {
      backgroundThrottling: false,
      offscreen: false,
    },
  })
  win.webContents.on('console-message', (_e, _level, message) => console.log('renderer:', message))
  win.webContents.on('did-fail-load', (_e, code, desc) => console.log('did-fail-load', code, desc))
  const html = fs
    .readFileSync(path.join(__dirname, 'index.html'), 'utf8')
    .replace('TOO_FONT_URL', fontUrl)
  const tmpHtml = path.join(__dirname, '.generated.html')
  fs.writeFileSync(tmpHtml, html)
  console.log('loading', tmpHtml)
  await win.loadFile(tmpHtml)
  console.log('loaded; waiting fonts')
  await Promise.race([
    win.webContents.executeJavaScript('window.__ready'),
    new Promise((resolve) => setTimeout(resolve, 8000)),
  ])
  console.log('fonts ready (or timeout)')
  await new Promise((resolve) => setTimeout(resolve, 600))

  const info = await win.webContents.executeJavaScript(`(() => {
    const r = (id) => {
      const el = document.getElementById(id)
      const b = el.getBoundingClientRect()
      return { x: b.x, y: b.y, w: b.width, h: b.height }
    }
    const range = document.createRange()
    const title = document.getElementById('title')
    range.selectNodeContents(title)
    const line = range.getClientRects()[0]
    return {
      dpr: devicePixelRatio,
      chrome: navigator.userAgent,
      time: r('time'),
      title: r('title'),
      button: r('button'),
      titleLine: { x: line.x, y: line.y, w: line.width, h: line.height },
    }
  })()`)
  console.log('info', JSON.stringify(info))

  const dbg = win.webContents.debugger
  dbg.attach('1.3')
  const shot = await dbg.sendCommand('Page.captureScreenshot', {
    format: 'png',
    fromSurface: true,
    captureBeyondViewport: false,
  })
  dbg.detach()
  fs.mkdirSync(path.dirname(outFile), { recursive: true })
  fs.writeFileSync(outFile, Buffer.from(shot.data, 'base64'))
  console.log('wrote', outFile)
  const meta = {
    electron: process.versions.electron,
    chrome: process.versions.chrome,
    node: process.versions.node,
    software,
    info,
  }
  fs.writeFileSync(outFile.replace(/\.png$/, '.json'), JSON.stringify(meta, null, 2))
  console.log(JSON.stringify(meta))
  app.quit()
}).catch((err) => {
  console.error('harness error', err)
  app.exit(1)
})

