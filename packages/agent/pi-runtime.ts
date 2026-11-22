import { mkdirSync, readFileSync, writeFileSync, existsSync, unlinkSync, readdirSync, realpathSync, lstatSync } from 'node:fs'
import { join, resolve, relative, isAbsolute } from 'node:path'
import { createReadTool, createWriteTool, createEditTool, createBashTool, createPowerShellTool, createGrepTool, createFindTool, createLsTool, DefaultPackageManager, DefaultResourceLoader, SettingsManager, type SessionManager } from '@earendil-works/pi-coding-agent'
import { piResourceKind, piTools, type PiResources, type PiInfo } from '../contracts/pi.ts'
import { z } from 'zod'
import { createRequire } from 'node:module'

export const nativeFactories = { read: createReadTool, write: createWriteTool, edit: createEditTool, bash: createBashTool, powershell: createPowerShellTool, grep: createGrepTool, find: createFindTool, ls: createLsTool }
export function nativeTool(name: string, cwd: string) { if (!piTools.includes(name as any)) throw new Error('未知 Pi 工具'); return nativeFactories[name as keyof typeof nativeFactories](cwd) }
export function projectInstructions(cwd: string) {
  return ['AGENTS.md','.pi/SYSTEM.md','.pi/APPEND_SYSTEM.md'].flatMap(file => {
    const path=join(cwd,file); if(!existsSync(path))return []
    validateNativePath(cwd,{path}); const text=readFileSync(path,'utf8')
    if(text.length>16000)throw new Error(`${file} 超过 16000 字符，请精简项目要求`)
    return [`\n[用户当前项目的 ${file} 要求]\n${text}`]
  }).join('\n')
}
export function validateNativePath(cwd: string, args: { path?: string }) {
  const target = resolve(cwd, args.path || '.'), rel = relative(cwd, target)
  if (isAbsolute(rel) || rel === '..' || rel.startsWith('..\\') || rel.startsWith('../')) throw new Error('文件路径超出当前工作区')
  let part = cwd
  for (const segment of rel.split(/[\\/]/).filter(Boolean)) {
    if (/[<>:"|?*\x00-\x1f]/.test(segment) || /[. ]$/.test(segment)) throw new Error('不支持此文件路径')
    part = join(part, segment)
    if (existsSync(part) && (lstatSync(part).isSymbolicLink() || realpathSync(part) !== resolve(part))) throw new Error('文件工具不跟随外部链接')
  }
}
/** Validate the graph before SessionManager follows parent links. Imported files are data. */
export function importedSession(text: string, id: string, cwd: string) {
  const rows = text.split(/\r?\n/).filter(line => line.trim()).map(line => JSON.parse(line))
  const header = z.object({ type: z.literal('session'), version: z.literal(3), timestamp: z.string(), id: z.string(), cwd: z.string() }).passthrough().parse(rows[0])
  if (rows.length > 20000) throw new Error('会话节点过多，请先在 Pi 中压缩或导出较短分支')
  const ids = new Set<string>()
  for (const row of rows.slice(1)) {
    const entry = z.object({ type: z.enum(['message','thinking_level_change','model_change','compaction','branch_summary','custom','label','session_info','custom_message']), id: z.string().min(1).max(200), parentId: z.string().nullable(), timestamp: z.string() }).passthrough().parse(row)
    if (ids.has(entry.id) || entry.parentId !== null && !ids.has(entry.parentId)) throw new Error('会话分支包含重复节点或无效引用')
    ids.add(entry.id)
    if (entry.type === 'message') z.object({ role: z.enum(['user','assistant','toolResult','bashExecution','custom']), content: z.union([z.string(),z.array(z.record(z.string(),z.unknown()))]).optional() }).passthrough().parse(entry.message)
    if (entry.type === 'compaction' || entry.type === 'branch_summary') z.string().parse(entry.summary)
  }
  return [{...header, id, cwd}, ...rows.slice(1)].map(row => JSON.stringify(row)).join('\n') + '\n'
}
export function sessionInfo(sm: SessionManager): PiInfo {
  const branch = new Set(sm.getBranch().map(entry => entry.id)); let inputTokens = 0, outputTokens = 0, cost = 0, messages = 0
  const entries = sm.getEntries().map(entry => {
    let text = '', role: string | undefined
    if (entry.type === 'message') {
      messages++; role = entry.message.role
      const content = 'content' in entry.message ? entry.message.content : ''; text = typeof content === 'string' ? content : Array.isArray(content) ? content.filter((b: any) => b.type === 'text').map((b: any) => b.text).join('\n') : ''
      if (entry.message.role === 'assistant') { inputTokens += entry.message.usage.input; outputTokens += entry.message.usage.output; cost += entry.message.usage.cost.total }
    } else if (entry.type === 'compaction' || entry.type === 'branch_summary') text = entry.summary
    return { id: entry.id, parentId: entry.parentId, type: entry.type, role, text: text.slice(0, 300), active: branch.has(entry.id) }
  })
  return { entries, inputTokens, outputTokens, cost, messages, leafId: sm.getLeafId(), sessionId: sm.getSessionId() }
}
const resourceSchema = z.object({ kind: piResourceKind, name: z.string().regex(/^[a-zA-Z0-9_-]{1,64}$/), enabled: z.boolean() }).strict()
export class PiResourcesStore {
  readonly directory: string
  readonly settings: SettingsManager
  readonly packages: DefaultPackageManager
  constructor(root: string) {
    this.directory = join(root, 'pi'); mkdirSync(this.directory, { recursive: true })
    this.settings = SettingsManager.create(this.directory, this.directory)
    const npmRoot = resolve(createRequire(import.meta.url).resolve('npm/package.json'), '..')
    this.settings.setNpmCommand([process.execPath, join(npmRoot, 'bin', 'npm-cli.js')])
    this.packages = new DefaultPackageManager({ cwd: this.directory, agentDir: this.directory, settingsManager: this.settings })
  }
  private index() { const path = join(this.directory, 'resources.json'); return existsSync(path) ? z.array(resourceSchema).parse(JSON.parse(readFileSync(path, 'utf8'))) : [] }
  private path(kind: z.infer<typeof piResourceKind>, name: string) { return join(this.directory, 'library', kind, kind === 'skills' ? `${name}/SKILL.md` : `${name}.${kind === 'extensions' ? 'ts' : 'md'}`) }
  list(): PiResources { return { version: '0.85.1', items: this.index().map(item => ({ ...item, text: readFileSync(this.path(item.kind, item.name), 'utf8') })), packages: this.packages.listConfiguredPackages().map(item => ({ source: item.source, installed: !!item.installedPath })) } }
  save(kind: z.infer<typeof piResourceKind>, name: string, text: string, enabled: boolean) {
    const item = resourceSchema.parse({ kind, name, enabled }), path = this.path(kind, name)
    mkdirSync(resolve(path, '..'), { recursive: true }); writeFileSync(path, text)
    writeFileSync(join(this.directory, 'resources.json'), JSON.stringify([...this.index().filter(i => i.kind !== kind || i.name !== name), item], null, 2))
    return this.list()
  }
  remove(kind: z.infer<typeof piResourceKind>, name: string) {
    resourceSchema.parse({ kind, name, enabled: false }); const items = this.index(); if (!items.some(i => i.kind === kind && i.name === name)) throw new Error('资源不存在')
    unlinkSync(this.path(kind, name)); writeFileSync(join(this.directory, 'resources.json'), JSON.stringify(items.filter(i => i.kind !== kind || i.name !== name), null, 2)); return this.list()
  }
  async loader(systemPrompt: string, extensions: boolean) {
    const paths = await this.packages.resolve(async () => 'error'), own = this.index().filter(i => i.enabled)
    const enabled = (kind: 'skills' | 'prompts' | 'extensions') => [...own.filter(i => i.kind === kind).map(i => this.path(i.kind, i.name)), ...paths[kind].filter(i => i.enabled).map(i => i.path)]
    const loader = new DefaultResourceLoader({ cwd: this.directory, agentDir: this.directory, settingsManager: this.settings, noExtensions: true, noSkills: true, noPromptTemplates: true, noThemes: true, noContextFiles: true, additionalExtensionPaths: extensions ? enabled('extensions') : [], additionalSkillPaths: enabled('skills'), additionalPromptTemplatePaths: enabled('prompts'), systemPrompt })
    await loader.reload(); const errors = loader.getExtensions().errors
    if (errors.length) throw new Error(`Pi 扩展加载失败：${errors.map(e => e.error).join('; ').slice(0, 500)}`)
    return loader
  }
}
