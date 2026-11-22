import { WebContentsView, type BrowserWindow } from 'electron'
import { randomUUID } from 'node:crypto'
import type { BrowserPort, BrowserPage, BrowserAction, BrowserStatus } from '../../../packages/contracts/browser.ts'
import { servePreview } from '../../../packages/agent/browser-preview.ts'

type Tab = { id: string; view: WebContentsView; contents: Electron.WebContents; shown: boolean; snapshot?: string; server?: Awaited<ReturnType<typeof servePreview>>; busy: boolean }
const world = 1001
export function browserURL(value: string) {
  const url = new URL(value)
  if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password) throw new Error('网页只支持不含账号密码的 HTTP / HTTPS 网址')
  return url.href
}
/** Sandboxed views: never attach the privileged application preload. */
export class AssistantBrowser implements BrowserPort {
  private tabs = new Map<string, Tab>()
  private mounted?: Tab
  constructor(private owner: () => BrowserWindow | undefined, private changed: (tabs: BrowserStatus[]) => void = () => {}) {}
  status(): BrowserStatus[] { return [...this.tabs.values()].filter(t=>!t.contents.isDestroyed()).map(t=>({sessionId:t.id,title:t.contents.getTitle(),url:t.contents.getURL(),loading:t.contents.isLoading(),canBack:t.contents.navigationHistory.canGoBack(),canForward:t.contents.navigationHistory.canGoForward(),shown:t.shown})) }
  private emit() { this.changed(this.status()) }
  private dispose(tab: Tab) {
    if(this.mounted===tab)this.layout()
    if(this.tabs.get(tab.id)===tab)this.tabs.delete(tab.id)
    tab.server?.close();tab.server=undefined
    if(!tab.contents.isDestroyed())tab.contents.close({waitForBeforeUnload:false})
    this.emit()
  }
  hide(id: string) { const tab=this.tabs.get(id);if(tab){tab.shown=false;if(this.mounted===tab)this.layout();this.emit()} }
  show(id: string) { this.tab(id).shown=true;this.emit() }
  layout(id?: string, bounds?: {x:number;y:number;width:number;height:number}) {
    const owner=this.owner(); if(!owner||owner.isDestroyed())return
    const next=id&&bounds?this.tabs.get(id):undefined
    if(this.mounted&&this.mounted!==next){owner.contentView.removeChildView(this.mounted.view);this.mounted=undefined}
    if(!next||!bounds||next.contents.isDestroyed())return
    if(this.mounted!==next){owner.contentView.addChildView(next.view);this.mounted=next}
    const [width,height]=owner.getContentSize(),zoom=owner.webContents.getZoomFactor(),x=Math.max(200,Math.round(bounds.x*zoom)),y=Math.max(44,Math.round(bounds.y*zoom))
    next.view.setBounds({x,y,width:Math.max(1,Math.min(Math.round(bounds.width*zoom),width-x)),height:Math.max(1,Math.min(Math.round(bounds.height*zoom),height-y-24))})
    next.view.setVisible(true)
  }
  private tab(id: string) {
    const tab = this.tabs.get(id)
    if (!tab || tab.contents.isDestroyed()) throw new Error('当前会话没有打开的网页，请先打开网页')
    return tab
  }
  private async bounded<T>(tab: Tab, work: (signal: AbortSignal) => Promise<T>, signal?: AbortSignal): Promise<T> {
    signal?.throwIfAborted()
    if (tab.busy) throw new Error('网页正在执行另一项操作，请稍后重试')
    tab.busy = true
    const controller = new AbortController()
    let timer: NodeJS.Timeout | undefined, abort: (() => void) | undefined
    try {
      return await Promise.race([work(controller.signal), new Promise<never>((_, reject) => {
        abort = () => { controller.abort(); if (!tab.contents.isDestroyed()) tab.contents.stop(); reject(new Error('网页操作已取消')) }
        signal?.addEventListener('abort', abort, { once: true })
        timer = setTimeout(() => { controller.abort(); if (!tab.contents.isDestroyed()) tab.contents.stop(); reject(new Error('网页加载或操作超过20秒，请重试或检查网络')) }, 20000)
      })])
    } finally { clearTimeout(timer); if (abort) signal?.removeEventListener('abort', abort); tab.busy = false }
  }
  private create(id: string) {
    if (this.tabs.size >= 4) throw new Error('已打开4个会话网页，请先关闭不用的网页窗口')
    const view = new WebContentsView({webPreferences:{sandbox:true,contextIsolation:true,nodeIntegration:false,webSecurity:true,partition:'too-browser-'+randomUUID(),spellcheck:false}})
    const tab: Tab = {id,view,contents:view.webContents,shown:true,busy:false};this.tabs.set(id,tab)
    const wc=view.webContents
    wc.session.setPermissionRequestHandler((_wc, _permission, callback) => callback(false))
    wc.session.setPermissionCheckHandler(() => false)
    wc.session.on('will-download', event => event.preventDefault())
    const guard = (event: Electron.Event, url: string) => { try { browserURL(url) } catch { event.preventDefault() } }
    wc.on('will-navigate', guard); wc.on('will-redirect', guard)
    wc.on('will-frame-navigate', event => { try { browserURL(event.url) } catch { event.preventDefault() } })
    wc.setWindowOpenHandler(() => ({ action: 'deny' }))
    wc.on('did-start-navigation', (_event, _url, _inPlace, mainFrame) => { if (mainFrame) tab.snapshot = undefined })
    wc.on('page-title-updated', event => { event.preventDefault(); this.title(tab) })
    wc.on('did-navigate', () => this.title(tab))
    wc.on('did-start-loading',()=>this.emit());wc.on('did-stop-loading',()=>this.emit())
    wc.on('destroyed',()=>{if(this.tabs.get(id)===tab){if(this.mounted===tab)this.layout();tab.server?.close();this.tabs.delete(id);this.emit()}})
    this.emit()
    return tab
  }
  private title(_tab: Tab) { this.emit() }
  private async snapshot(tab: Tab): Promise<BrowserPage> {
    const snapshot = randomUUID(), wc = tab.contents
    const data = await wc.executeJavaScriptInIsolatedWorld(world, [{ code: `(()=>{
      const visible=e=>e.getClientRects().length&&getComputedStyle(e).visibility!=='hidden';
      const all=[...document.querySelectorAll('a[href],button,input:not([type=hidden]),textarea,select,[role=button],[contenteditable=true]')].filter(visible);
      globalThis.tooRefs=all.slice(0,100); globalThis.tooSnapshot=${JSON.stringify(snapshot)};
      const text=(document.body?.innerText||'');
      return {text:text.slice(0,20000),truncated:text.length>20000||all.length>100,controls:globalThis.tooRefs.map((e,i)=>({ref:i+1,role:e.getAttribute('role')||e.tagName.toLowerCase(),name:(e.getAttribute('aria-label')||e.labels?.[0]?.innerText||e.innerText||e.getAttribute('placeholder')||e.getAttribute('name')||e.getAttribute('type')||'').slice(0,180),...(e.tagName==='A'?{href:e.href}:{})}))};
    })()` }])
    tab.snapshot = snapshot
    return { kind: 'browser', title: wc.getTitle().slice(0, 200), url: wc.getURL(), snapshot, ...data }
  }
  async open(id: string, target: { url: string } | { root: string; path: string }, signal?: AbortSignal) {
    signal?.throwIfAborted()
    if ('url' in target) browserURL(target.url)
    const tab = this.tabs.get(id) || this.create(id)
    return this.bounded(tab, async signal => {
      const server = 'root' in target ? await servePreview(target.root, target.path) : undefined
      try {
        signal?.throwIfAborted()
        signal.throwIfAborted()
        await tab.contents.loadURL(server?.url || browserURL((target as { url: string }).url))
        signal?.throwIfAborted()
        tab.server?.close(); tab.server = server
        tab.shown=true; this.title(tab)
        return await this.snapshot(tab)
      } catch (error) { server?.close(); throw error }
    }, signal)
  }
  async read(id: string, screenshot: boolean, signal?: AbortSignal) {
    const tab = this.tab(id)
    return this.bounded(tab, async signal => ({ page: await this.snapshot(tab), ...(screenshot ? { image: (await tab.contents.capturePage()).resize({ width: 1280 }).toJPEG(75).toString('base64') } : {}) }), signal)
  }
  async action(id: string, action: BrowserAction, signal?: AbortSignal) {
    const tab = this.tab(id), wc = tab.contents
    return this.bounded(tab, async signal => {
      if (action.action === 'close') { const page = await this.snapshot(tab); this.dispose(tab); return { ...page, closed: true } }
      if (action.action === 'show') { tab.shown=true; this.emit() }
      if (action.action === 'click' || action.action === 'fill') {
        if (tab.snapshot !== action.snapshot) throw new Error('网页已变化，请重新读取网页后再操作')
        await wc.executeJavaScriptInIsolatedWorld(world, [{ code: `(()=>{
          if(globalThis.tooSnapshot!==${JSON.stringify(action.snapshot)})throw Error('网页已变化，请重新读取');
          const e=globalThis.tooRefs?.[${action.ref - 1}];if(!e?.isConnected||!e.getClientRects().length||e.disabled)throw Error('控件已不可用，请重新读取');
          e.scrollIntoView({block:'center'});e.focus();
          ${action.action === 'click' ? "if(e.tagName==='A'){const u=new URL(e.href);if(!['http:','https:'].includes(u.protocol))throw Error('不支持此链接');e.target='_self'}e.click();" : `if(e instanceof HTMLInputElement&&['password','file'].includes(e.type))throw Error('请用户在网页中自行填写密码或选择文件');const text=${JSON.stringify(action.text)};if(e instanceof HTMLInputElement||e instanceof HTMLTextAreaElement||e instanceof HTMLSelectElement){Object.getOwnPropertyDescriptor(Object.getPrototypeOf(e),'value').set.call(e,text)}else if(e.isContentEditable){e.textContent=text}else throw Error('此控件不能填写');e.dispatchEvent(new Event('input',{bubbles:true}));e.dispatchEvent(new Event('change',{bubbles:true}));`}
        })()` }], true)
      }
      if (action.action === 'press') { const key = ({ ArrowUp: 'Up', ArrowDown: 'Down', ArrowLeft: 'Left', ArrowRight: 'Right', Space: 'Space' } as Record<string, string>)[action.key] || action.key; wc.sendInputEvent({ type: 'keyDown', keyCode: key }); wc.sendInputEvent({ type: 'keyUp', keyCode: key }) }
      if (action.action === 'scroll') await wc.executeJavaScriptInIsolatedWorld(world, [{ code: `window.scrollBy(0,${action.pixels})` }])
      if (action.action === 'reload') wc.reload()
      if (action.action === 'back' && wc.navigationHistory.canGoBack()) wc.navigationHistory.goBack()
      if (action.action === 'forward' && wc.navigationHistory.canGoForward()) wc.navigationHistory.goForward()
      // Allow dispatched navigation and page event handlers to settle; never wait on network-idle.
      await new Promise(resolve => setTimeout(resolve, 200))
      while (wc.isLoadingMainFrame()) { signal?.throwIfAborted(); await new Promise(resolve => setTimeout(resolve, 100)) }
      signal?.throwIfAborted()
      return this.snapshot(tab)
    }, signal)
  }
  async close() { this.layout(); for (const tab of [...this.tabs.values()]) this.dispose(tab) }
}
