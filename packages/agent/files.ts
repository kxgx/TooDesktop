import { mkdir, readFile, writeFile, realpath, stat, copyFile, rm } from 'node:fs/promises'
import { resolve, join, extname, relative, isAbsolute } from 'node:path'
import { Worker } from 'node:worker_threads'
import { randomUUID } from 'node:crypto'
import type { BrowserPort } from '../contracts/browser.ts'
import type { AgentStore } from './store.ts'
import type { AssistantFile, AIImage } from '../contracts/assistant.ts'

type PreparedImage = { bytes: Buffer; width: number; height: number; thumbnail: string }
export type FilePort = { beforeAction?(announcement:string,signal:AbortSignal):Promise<void>;/** Ask the user before this tool acts (图零零's 需要确认); false = declined. Undefined = no gate. */confirm?(request:{tool:string;label:string;summary:string},signal:AbortSignal):Promise<boolean>;actions?:{list():{id:string;label:string;describe:string}[];play(id:string):void};games?:{list():{id:string;name:string;aliases:string[]}[];launch(id:string,signal?:AbortSignal):Promise<{text:string}>};browser?: BrowserPort; reveal(path: string): Promise<void>; folder(path: string): Promise<void>; chooseFolder?(): Promise<string | undefined>; image?(bytes: Buffer): PreparedImage | Promise<PreparedImage> }
export class AssistantFiles {
  constructor(private root: string, private store: AgentStore, private port?: FilePort, private workerPath: string | URL = new URL('./document-worker.js', import.meta.url)) {}
  private async safe(...parts: string[]) {
    await mkdir(this.root, { recursive: true })
    const root = await realpath(this.root), path = resolve(root, ...parts)
    const rel = relative(root, path)
    if (isAbsolute(rel) || rel.startsWith('..')) throw new Error('工作文件路径超出范围')
    // Reparse points / junctions must not turn a managed path into external access.
    let current = root
    for (const part of rel.split(/[\\/]/).filter(Boolean)) {
      current = join(current, part)
      try { if (relative(root, await realpath(current)).startsWith('..') || isAbsolute(relative(root, await realpath(current)))) throw new Error('工作目录链接超出范围') }
      catch (error) { if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error }
    }
    return path
  }
  async folder(sessionId: string) { this.store.session(sessionId); const path = await this.safe(sessionId); await mkdir(path, { recursive: true }); if (!this.port) throw new Error('当前环境不能打开文件目录'); await this.port.folder(path) }
  get(sessionId: string, id: string) { const file = this.store.files(sessionId).find(file => file.id === id); if (!file) throw new Error('文件不在当前工作空间，请重新选择'); return file }
  private name(value: string, output: boolean) {
    if (!/^[^<>:"/\\|?*\x00-\x1f]{1,180}$/.test(value) || /[. ]$/.test(value) || /^(con|prn|aux|nul|com[0-9]|lpt[0-9])(?:\.|$)/i.test(value)) throw new Error('文件名无效')
    if (!(output ? ['.md', '.txt', '.csv', '.json', '.html', '.htm', '.css', '.js', '.mjs', '.cjs', '.jsx', '.ts', '.tsx', '.py', '.ps1', '.sh', '.yaml', '.yml', '.xml', '.svg', '.sql'] : ['.md', '.txt', '.csv', '.json', '.html', '.htm', '.css', '.js', '.mjs', '.cjs', '.jsx', '.ts', '.tsx', '.py', '.ps1', '.sh', '.yaml', '.yml', '.xml', '.svg', '.sql', '.pdf', '.png', '.jpg', '.jpeg', '.webp']).includes(extname(value).toLowerCase())) throw new Error('支持常见 UTF-8 文本与代码（HTML、CSS、JS、TS、Python等）；图片和PDF仅作为资料导入')
    return value
  }
  private parsePDF(path: string): Promise<string[]> {
    return new Promise((resolve, reject) => {
      const worker = new Worker(this.workerPath, { workerData: { path }, resourceLimits: { maxOldGenerationSizeMb: 256 } })
      const timer = setTimeout(() => { void worker.terminate(); reject(new Error('PDF 解析超过 30 秒，请拆分文件或复制诊断')) }, 30000)
      worker.once('message', result => { clearTimeout(timer); void worker.terminate(); result.error ? reject(new Error(result.error)) : resolve(result.pages) })
      worker.once('error', () => { clearTimeout(timer); reject(new Error('PDF 解析组件异常，请复制诊断')) })
      worker.once('exit', code => { clearTimeout(timer); if (code) reject(new Error('PDF 解析未完成，请复制诊断')) })
    })
  }
  async import(sessionId: string, name: string, base64: string) {
    this.store.session(sessionId); this.name(name, false)
    if (!/^[A-Za-z0-9+/]*={0,2}$/.test(base64)) throw new Error('附件数据无效')
    const bytes = Buffer.from(base64, 'base64')
    if (!bytes.length || bytes.length > 10 * 1024 * 1024) throw new Error('每份附件须在 10 MB 以内')
    const file: AssistantFile = { id: randomUUID(), sessionId, name, kind: 'input', bytes: bytes.length, pages: 1, revision: 1, createdAt: new Date().toISOString() }
    const directory = await this.safe(sessionId, 'inputs', file.id); await mkdir(directory, { recursive: true })
    try {
    const path = await this.safe(sessionId, 'inputs', file.id, name); await writeFile(path, bytes, { flag: 'wx' })
    let pages: string[]
    if (['.png', '.jpg', '.jpeg', '.webp'].includes(extname(name).toLowerCase())) {
      if (!this.port?.image) throw new Error('图片解析组件尚未就绪')
      const image = await this.port.image(bytes)
      if (image.bytes.length > 800000) throw new Error('图片压缩后仍过大，请缩小图片')
      file.image = { mimeType: 'image/jpeg', width: image.width, height: image.height, thumbnail: image.thumbnail }
      await mkdir(await this.safe(sessionId, 'inputs', file.id, '_parsed'))
      await writeFile(await this.safe(sessionId, 'inputs', file.id, '_parsed', 'image.jpg'), image.bytes, { flag: 'wx' })
      pages = ['图片资料；仅在用户将此图作为附件发送时提供视觉内容。']
    } else if (extname(name).toLowerCase() === '.pdf') pages = await this.parsePDF(path)
    else {
      let text: string
      try { text = new TextDecoder('utf-8', { fatal: true }).decode(bytes) } catch { throw new Error('文字文件需要 UTF-8 编码，请转换后导入') }
      if (text.includes('\0') || text.length > 300000) throw new Error('文字文件无效或超过 30 万字符')
      pages = [text]
    }
    file.pages = pages.length
    await mkdir(await this.safe(sessionId, 'inputs', file.id, '_parsed'), { recursive: true })
    await writeFile(await this.safe(sessionId, 'inputs', file.id, '_parsed', 'text.json'), JSON.stringify(pages), { flag: 'wx' })
      this.store.addFile(file); return file
    } catch (error) {
      // Revalidate the generated directory immediately before recursive rollback.
      await rm(await this.safe(sessionId, 'inputs', file.id), { recursive: true, force: true })
      throw error
    }
  }
  async read(sessionId: string, fileId: string, page = 1, offset = 0, limit = 10000) {
    const file = this.get(sessionId, fileId), group = file.kind === 'input' ? 'inputs' : 'outputs'
    if (file.image) { const image = await this.image(sessionId, fileId); return { file, page: 1, offset: 0, totalCharacters: 0, text: '图片资料，原件保存在本地工作目录。', nextOffset: null, imageDataUrl: 'data:' + image.mimeType + ';base64,' + image.data } }
    const path = await this.safe(sessionId, group, file.id, ...(file.kind === 'input' ? ['_parsed', 'text.json'] : [file.name]))
    if ((await stat(path)).size > 2 * 1024 * 1024) throw new Error('工作文件已在外部改变，大小超过读取限制')
    const pages: string[] = file.kind === 'input' ? JSON.parse(await readFile(path, 'utf8')) : [await readFile(path, 'utf8')]
    if (!Array.isArray(pages) || typeof pages[page - 1] !== 'string' || offset > pages[page - 1].length) throw new Error('页码或文字位置无效')
    const text = pages[page - 1]
    return { file, page, offset, totalCharacters: text.length, text: text.slice(offset, offset + limit), nextOffset: offset + limit < text.length ? offset + limit : null }
  }
  async image(sessionId: string, id: string): Promise<AIImage> {
    const file = this.get(sessionId, id); if (!file.image) throw new Error('文件不是图片')
    const path = await this.safe(sessionId, 'inputs', id, '_parsed', 'image.jpg')
    if ((await stat(path)).size > 800000) throw new Error('图片在外部改变，超过大小限制')
    return { data: (await readFile(path)).toString('base64'), mimeType: file.image.mimeType }
  }
  async write(sessionId: string, name: string, text: string, previousId?: string) {
    this.store.session(sessionId); this.name(name, true)
    const previous = previousId ? this.get(sessionId, previousId) : undefined
    if (previous && (previous.kind !== 'output' || previous.name !== name)) throw new Error('只能为同名成果创建新版本，不能改写输入资料')
    if (text.length > 100000) throw new Error('单份成果超过 10 万字符')
    if (extname(name) === '.json') { try { JSON.parse(text) } catch { throw new Error('JSON 成果格式无效') } }
    const file: AssistantFile = { id: randomUUID(), sessionId, name, kind: 'output', bytes: Buffer.byteLength(text), pages: 1, createdAt: new Date().toISOString(), revision: previous ? previous.revision + 1 : 1, previousId }
    const directory = await this.safe(sessionId, 'outputs', file.id); await mkdir(directory, { recursive: true })
    await writeFile(await this.safe(sessionId, 'outputs', file.id, name), text, { flag: 'wx' })
    this.store.addFile(file); return file
  }
  async browserTarget(sessionId: string, fileId: string) {
    const file = this.get(sessionId, fileId)
    if (!/\.html?$/i.test(file.name)) throw new Error('仅 HTML 成果可直接运行，其他项目请用命令启动后打开网址')
    const root = await this.safe(sessionId, file.kind === 'input' ? 'inputs' : 'outputs', file.id)
    await stat(await this.safe(sessionId, file.kind === 'input' ? 'inputs' : 'outputs', file.id, file.name))
    return { root, path: file.name }
  }
  async reveal(sessionId: string, fileId: string) {
    const file = this.get(sessionId, fileId), path = await this.safe(sessionId, file.kind === 'input' ? 'inputs' : 'outputs', file.id, file.name)
    await stat(path); if (!this.port) throw new Error('当前环境不能打开文件目录'); await this.port.reveal(path)
  }
  async clone(sourceId: string, targetId: string) {
    for (const file of this.store.files(sourceId)) {
      const group = file.kind === 'input' ? 'inputs' : 'outputs', target = await this.safe(targetId, group, file.id)
      await mkdir(target, { recursive: true })
      await copyFile(await this.safe(sourceId, group, file.id, file.name), join(target, file.name))
      if (file.kind === 'input') { await mkdir(join(target, '_parsed')); await copyFile(await this.safe(sourceId, group, file.id, '_parsed', 'text.json'), join(target, '_parsed', 'text.json')) }
      this.store.addFile({ ...file, sessionId: targetId })
    }
  }
}
