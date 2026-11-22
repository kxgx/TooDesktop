import { mkdir, realpath, lstat, opendir, open, rename, unlink, link } from 'node:fs/promises'
import { resolve, relative, isAbsolute, join, dirname, extname } from 'node:path'
import { createHash, randomUUID } from 'node:crypto'
import type { AgentStore } from './store.ts'
import type { FilePort } from './files.ts'
import type { AssistantWorkspaceInfo, WorkspaceBinding, WorkspaceDocument, WorkspaceListing } from '../contracts/workspaces.ts'

const maxBytes = 1024 * 1024
const textExtensions = new Set(['.txt', '.md', '.csv', '.json', '.ts', '.tsx', '.js', '.jsx', '.mjs', '.cjs', '.css', '.html', '.xml', '.yaml', '.yml', '.toml', '.py', '.rs', '.sql', '.log', '.ini', '.ps1'])
const ignored = new Set(['.git', 'node_modules', '.runtime', '.tools', '.data', '.env', 'dist', 'out'])
const hash = (bytes: Uint8Array) => createHash('sha256').update(bytes).digest('hex')
const inside = (root: string, path: string) => { const rel = relative(root, path); return !isAbsolute(rel) && rel !== '..' && !rel.startsWith('..' + (process.platform === 'win32' ? '\\' : '/')) }

/** File access is main-owned; no shell and no claim of OS process sandboxing. */
export class WorkspaceService {
  private mutations = new Map<string, Promise<unknown>>()
  constructor(private root: string, private store: AgentStore, private port?: FilePort) {}
  async create(name: string, storage: 'managed' | 'linked') {
    const id = randomUUID(), directory = storage === 'managed' ? id : await this.port?.chooseFolder?.()
    if (!directory) return undefined
    if (storage === 'managed') await mkdir(join(this.root, id), { recursive: true })
    const item: AssistantWorkspaceInfo = { id, name, storage, directory: storage === 'linked' ? await realpath(directory) : directory, instructions: '', writable: true, archived: false, revision: 1 }
    this.store.saveWorkspace(item); return item
  }
  async binding(id: string): Promise<WorkspaceBinding> {
    const item = this.store.workspace(id), path = item.storage === 'managed' ? join(this.root, item.id) : item.directory
    let root: string
    try { root = await realpath(path); if (!(await lstat(root)).isDirectory()) throw new Error() } catch { throw new Error('工作区目录不可用，请在助手设置中重新关联文件夹') }
    if (item.storage === 'managed') { const base = await realpath(this.root); if (!inside(base, root)) throw new Error('托管工作区目录已被替换为外部链接') }
    return { ...item, root }
  }
  async relink(id: string) {
    const item = this.store.workspace(id); if (item.storage !== 'linked') throw new Error('仅关联文件夹可以重新关联')
    const directory = await this.port?.chooseFolder?.(); if (!directory) return
    this.store.saveWorkspace({ ...item, directory: await realpath(directory), revision: item.revision + 1 })
  }
  async folder(id: string) { const binding = await this.binding(id); if (!this.port) throw new Error('文件夹打开组件不可用'); await this.port.folder(binding.root) }
  private async safe(binding: WorkspaceBinding, input: string, create = false) {
    // Refuse junctions/symlinks, alternate streams, Windows reserved names and traversal.
    const parts = input.replaceAll('\\', '/').split('/').filter(Boolean)
    if (isAbsolute(input) || /^[\\/]/.test(input) || parts.some(part => part === '..' || part === '.' || /[<>:"|?*\x00-\x1f]/.test(part) || /[. ]$/.test(part) || /^(con|prn|aux|nul|com[0-9]|lpt[0-9])(?:\.|$)/i.test(part))) throw new Error('请使用工作区内的相对路径')
    if (await realpath(binding.root) !== binding.root) throw new Error('工作区目录已变化，请重新打开')
    let path = binding.root
    for (const part of parts) {
      path = join(path, part)
      try { if ((await lstat(path)).isSymbolicLink() || !inside(binding.root, await realpath(path))) throw new Error('工作区不访问符号链接或外部目录') }
      catch (error) { if (!(create && (error as NodeJS.ErrnoException).code === 'ENOENT')) throw error }
    }
    if (!inside(binding.root, path)) throw new Error('路径超出工作区')
    return path
  }
  private async bytes(binding: WorkspaceBinding, path: string) {
    if (!textExtensions.has(extname(path).toLowerCase())) throw new Error('此文件暂不支持文字预览或编辑，请在文件夹中打开；PDF可添加为会话资料')
    const target = await this.safe(binding, path), file = await open(target, 'r')
    try {
      const stat = await file.stat(); if (!stat.isFile() || stat.size > maxBytes) throw new Error('文字文件须在 1 MB 以内，请拆分后读取')
      const data = Buffer.alloc(maxBytes + 1), { bytesRead } = await file.read(data, 0, data.length, 0)
      if (bytesRead > maxBytes) throw new Error('文件过大')
      const bytes = data.subarray(0, bytesRead)
      let text: string; try { text = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(bytes) } catch { throw new Error('仅支持 UTF-8 文字文件，请转换编码后重试') }
      if (text.includes('\0')) throw new Error('不能将二进制文件作为文字读取')
      return { text, version: hash(bytes), bytes }
    } finally { await file.close() }
  }
  async read(binding: WorkspaceBinding, path: string, offset = 0, limit = 10000): Promise<WorkspaceDocument> {
    const result = await this.bytes(binding, path), end = Math.min(offset + limit, result.text.length)
    return { workspaceId: binding.id, path, text: result.text.slice(offset, end), version: result.version, offset, totalCharacters: result.text.length, ...(end < result.text.length ? { nextOffset: end } : {}) }
  }
  async list(binding: WorkspaceBinding, path = '', query?: string, content = false, signal?: AbortSignal): Promise<WorkspaceListing> {
    const entries: WorkspaceListing['entries'] = [], pending = [path], needle = query?.toLocaleLowerCase(), result = { workspaceId: binding.id, path, entries, truncated: false }
    let visited = 0
    while (pending.length) {
      signal?.throwIfAborted()
      const current = pending.shift()!, target = await this.safe(binding, current), handle = await opendir(target)
      for await (const item of handle) {
        signal?.throwIfAborted()
        if (++visited > 3000 || entries.length >= 150) { result.truncated = true; return result }
        if (item.isSymbolicLink() || ignored.has(item.name) || item.name.startsWith('.env.') || item.name.startsWith('.too-')) continue
        const child = [current, item.name].filter(Boolean).join('/')
        if (item.isDirectory()) { if (needle) pending.push(child); if (!needle || !content && child.toLocaleLowerCase().includes(needle)) entries.push({ path: child, directory: true }); continue }
        if (!item.isFile()) continue
        if (!needle || !content && child.toLocaleLowerCase().includes(needle)) entries.push({ path: child, directory: false })
        else if (content) {
          try { const value = await this.bytes(binding, child); const lines = value.text.split('\n'); for (let i = 0; i < lines.length; i++) if (lines[i].toLocaleLowerCase().includes(needle)) { entries.push({ path: child, directory: false, line: i + 1, excerpt: lines[i].slice(0, 240) }); if (entries.length >= 150) { result.truncated = true; return result } } }
          catch (error) { if (signal?.aborted) throw error; /* Unsupported/unreadable files are not searchable text. */ }
        }
      }
      if (!needle) break
    }
    entries.sort((a, b) => Number(b.directory) - Number(a.directory) || a.path.localeCompare(b.path)); return result
  }
  async write(binding: WorkspaceBinding, path: string, text: string, expected?: string, edit?: { oldText: string; newText: string }, signal?: AbortSignal) {
    const key = binding.root.toLocaleLowerCase(), previous = this.mutations.get(key) || Promise.resolve()
    const work = previous.catch(() => {}).then(async () => {
      signal?.throwIfAborted()
      if (!binding.writable) throw new Error('此工作区只读，请在工作区设置中启用文件修改')
      if (!path || !textExtensions.has(extname(path).toLowerCase())) throw new Error('请选择支持的文字文件扩展名')
      const target = await this.safe(binding, path, true)
      let before = '', backupId: string | undefined, original: Awaited<ReturnType<WorkspaceService['bytes']>> | undefined
      try { original = await this.bytes(binding, path) } catch (error) { if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error }
      if (expected ? original?.version !== expected : !!original) throw new Error('文件已变化或已存在，请重新读取并使用最新 version 编辑')
      if (edit) {
        if (!original || !edit.oldText || original.text.split(edit.oldText).length !== 2) throw new Error('待替换内容必须在文件中精确出现一次，请重新读取')
        before = edit.oldText; text = original.text.replace(edit.oldText, () => edit.newText)
      } else before = original?.text || ''
      if (Buffer.byteLength(text) > maxBytes || text.includes('\0')) throw new Error('文字文件须在 1 MB 以内且不能包含二进制内容')
      await mkdir(dirname(target), { recursive: true }); await this.safe(binding, path, true)
      const temp = join(dirname(target), `.too-${randomUUID()}.tmp`)
      const file = await open(temp, 'wx')
      try { await file.writeFile(text, 'utf8'); await file.sync() } finally { await file.close() }
      try {
        signal?.throwIfAborted(); await this.safe(binding, path, true)
        if (original) {
          const current = await this.bytes(binding, path); if (current.version !== original.version) throw new Error('文件在编辑期间发生变化，请重新读取')
          const backupRoot = join(this.root, '.versions', binding.id); await mkdir(backupRoot, { recursive: true })
          // Backups stay in portable app data, never in the user's linked folder.
          backupId = randomUUID()
          const backup = await open(join(backupRoot, `${backupId}.txt`), 'wx'); try { await backup.writeFile(original.bytes) } finally { await backup.close() }
          const metadata = await open(join(backupRoot, `${backupId}.json`), 'wx'); try { await metadata.writeFile(JSON.stringify({ path, version: original.version, createdAt: new Date().toISOString() })) } finally { await metadata.close() }
          await rename(temp, target)
        } else {
          // Publish the complete file atomically and fail if a target appeared meanwhile.
          await link(temp, target)
          await unlink(temp)
        }
      } catch (error) { await unlink(temp).catch(() => {}); throw error }
      return { workspaceId: binding.id, path, changed: true, before: before.slice(0, 12000), after: (edit ? edit.newText : text).slice(0, 12000), truncated: before.length > 12000 || (edit ? edit.newText : text).length > 12000, version: hash(Buffer.from(text)), backupId }
    })
    this.mutations.set(key, work); try { return await work } finally { if (this.mutations.get(key) === work) this.mutations.delete(key) }
  }
}
