import { createHash } from 'node:crypto'
import { createReadStream, createWriteStream, existsSync, mkdirSync, statSync } from 'node:fs'
import { readFile, rename, rm, statfs, writeFile } from 'node:fs/promises'
import { dirname, isAbsolute, join, relative, resolve } from 'node:path'
import { Readable } from 'node:stream'
import { pipeline } from 'node:stream/promises'
import { z } from 'zod'

const identifier = z.string().regex(/^[a-z0-9][a-z0-9._-]{0,79}$/i)
const modelPath = z.string().min(1).max(300).refine(value => !isAbsolute(value) && !value.split(/[\\/]/).includes('..'), '模型路径必须是仓库内的相对路径')
const artifactSchema = z.object({
  id: identifier,
  path: modelPath,
  bytes: z.number().int().positive(),
  sha256: z.string().regex(/^[a-f0-9]{64}$/),
  urls: z.array(z.string().url().startsWith('https://')).min(1).max(5)
}).strict()
const profileSchema = z.object({ id: identifier, name: z.string().min(1).max(100), variant: z.enum(['fl2va', 'ref2va']), artifactIds: z.array(identifier).min(1).max(20) }).strict()
export const h3ModelCatalogSchema = z.object({ schemaVersion: z.literal(1), repository: z.string().min(1).max(200), license: z.string().min(1).max(200), artifacts: z.array(artifactSchema).min(1).max(100), profiles: z.array(profileSchema).min(1).max(20) }).strict().superRefine((catalog, context) => {
  const artifactIds = new Set(catalog.artifacts.map(artifact => artifact.id))
  if (artifactIds.size !== catalog.artifacts.length) context.addIssue({ code: 'custom', message: 'H3 模型文件 ID 重复' })
  if (new Set(catalog.artifacts.map(artifact => artifact.path.toLowerCase())).size !== catalog.artifacts.length) context.addIssue({ code: 'custom', message: 'H3 模型目标路径重复' })
  if (new Set(catalog.profiles.map(profile => profile.id)).size !== catalog.profiles.length) context.addIssue({ code: 'custom', message: 'H3 模型配置 ID 重复' })
  for (const profile of catalog.profiles) for (const id of profile.artifactIds) if (!artifactIds.has(id)) context.addIssue({ code: 'custom', message: `H3 模型配置引用了不存在的文件 ${id}` })
})

export type H3ModelCatalog = z.infer<typeof h3ModelCatalogSchema>
export type H3ModelProgress = { profileId: string; artifactId: string; fileName: string; completedBytes: number; totalBytes: number; profileCompletedBytes: number; profileTotalBytes: number; source: string; stage: 'checking' | 'downloading' | 'verifying' }
type Receipt = { schemaVersion: 1; profileId: string; verifiedAt: string; artifacts: { id: string; path: string; bytes: number; sha256: string }[] }
type LicenseAcceptance = { schemaVersion: 1; license: string; acceptedAt: string }

function within(root: string, path: string) {
  const result = resolve(root, path), relation = relative(resolve(root), result)
  if (!relation || (!relation.startsWith('..') && !isAbsolute(relation))) return result
  throw new Error('模型文件路径超出共享仓库')
}

async function sha256(path: string, signal?: AbortSignal) {
  const hash = createHash('sha256'), stream = createReadStream(path)
  if (signal) signal.addEventListener('abort', () => stream.destroy(signal.reason instanceof Error ? signal.reason : new Error('下载已取消')), { once: true })
  for await (const chunk of stream) hash.update(chunk)
  return hash.digest('hex')
}

export class H3ModelRepository {
  readonly catalog: H3ModelCatalog
  readonly modelsRoot: string
  private installing = false
  constructor(private root: string, catalog: unknown, private fetcher: typeof fetch = fetch) {
    this.catalog = h3ModelCatalogSchema.parse(catalog)
    this.modelsRoot = join(root, 'models')
    mkdirSync(this.modelsRoot, { recursive: true })
    mkdirSync(join(root, 'receipts'), { recursive: true })
  }

  profile(id: string) {
    const profile = this.catalog.profiles.find(item => item.id === id)
    if (!profile) throw new Error(`未知的 H3 模型配置 ${id}`)
    const artifacts = profile.artifactIds.map(artifactId => this.catalog.artifacts.find(item => item.id === artifactId)!)
    return { ...profile, artifacts, bytes: artifacts.reduce((total, artifact) => total + artifact.bytes, 0) }
  }

  private receiptPath(profileId: string) { return join(this.root, 'receipts', `${profileId}.json`) }
  private licenseAcceptancePath() { return join(this.root, 'receipts', 'minimax-h3-license.json') }

  async licenseAccepted() {
    try {
      const acceptance = JSON.parse(await readFile(this.licenseAcceptancePath(), 'utf8')) as LicenseAcceptance
      return acceptance.schemaVersion === 1 && acceptance.license === this.catalog.license && Boolean(Date.parse(acceptance.acceptedAt))
    } catch { return false }
  }

  async acceptLicense() {
    const target = this.licenseAcceptancePath(), partial = `${target}.partial`
    const acceptance: LicenseAcceptance = { schemaVersion: 1, license: this.catalog.license, acceptedAt: new Date().toISOString() }
    await writeFile(partial, JSON.stringify(acceptance, null, 2), { flag: 'w' }); await rename(partial, target)
  }

  private async trusted(profileId: string) {
    try {
      const receipt = JSON.parse(await readFile(this.receiptPath(profileId), 'utf8')) as Receipt
      const profile = this.profile(profileId)
      return receipt.schemaVersion === 1 && receipt.profileId === profileId && profile.artifacts.every(artifact => {
        const saved = receipt.artifacts.find(item => item.id === artifact.id)
        const target = within(this.modelsRoot, artifact.path)
        return saved?.path === artifact.path && saved.bytes === artifact.bytes && saved.sha256 === artifact.sha256 && existsSync(target) && statSync(target).size === artifact.bytes
      })
    } catch { return false }
  }

  async verify(profileId: string, signal?: AbortSignal) {
    const profile = this.profile(profileId)
    for (const artifact of profile.artifacts) {
      signal?.throwIfAborted()
      const target = within(this.modelsRoot, artifact.path)
      if (!existsSync(target) || statSync(target).size !== artifact.bytes || await sha256(target, signal) !== artifact.sha256) return false
    }
    await this.writeReceipt(profileId)
    return true
  }

  private async writeReceipt(profileId: string) {
    const profile = this.profile(profileId)
    const receipt: Receipt = { schemaVersion: 1, profileId, verifiedAt: new Date().toISOString(), artifacts: profile.artifacts.map(({ id, path, bytes, sha256 }) => ({ id, path, bytes, sha256 })) }
    const target = this.receiptPath(profileId), partial = `${target}.partial`
    await writeFile(partial, JSON.stringify(receipt, null, 2), { flag: 'w' }); await rename(partial, target)
  }

  async status(profileId: string) {
    const profile = this.profile(profileId), ready = await this.trusted(profileId)
    const installedBytes = profile.artifacts.reduce((total, artifact) => {
      const target = within(this.modelsRoot, artifact.path)
      return total + (existsSync(target) ? Math.min(statSync(target).size, artifact.bytes) : 0)
    }, 0)
    return { profileId, ready, installedBytes, totalBytes: profile.bytes }
  }

  async install(profileId: string, onProgress: (progress: H3ModelProgress) => void = () => {}, signal: AbortSignal = new AbortController().signal) {
    if (this.installing) throw new Error('已有 H3 模型正在下载')
    this.installing = true
    try {
      const profile = this.profile(profileId)
      if (await this.trusted(profileId)) return this.status(profileId)
      let reusableBytes = 0
      for (const artifact of profile.artifacts) {
        const target = within(this.modelsRoot, artifact.path)
        if (existsSync(target) && statSync(target).size === artifact.bytes && await sha256(target, signal) === artifact.sha256) reusableBytes += artifact.bytes
      }
      const requiredBytes = profile.bytes - reusableBytes
      const disk = await statfs(this.modelsRoot)
      if (disk.bavail * disk.bsize < requiredBytes + 2 * 1024 ** 3) throw new Error(`磁盘空间不足，需要至少 ${Math.ceil((requiredBytes + 2 * 1024 ** 3) / 1024 ** 3)} GiB 可用空间`)
      let completedBefore = reusableBytes
      for (const artifact of profile.artifacts) {
        signal.throwIfAborted()
        const target = within(this.modelsRoot, artifact.path), fileName = artifact.path.split(/[\\/]/).at(-1)!
        mkdirSync(dirname(target), { recursive: true })
        if (existsSync(target) && statSync(target).size === artifact.bytes && await sha256(target, signal) === artifact.sha256) continue
        const partial = `${target}.partial`
        let lastError: unknown
        for (const source of artifact.urls) {
          try {
            let offset = existsSync(partial) ? Math.min(statSync(partial).size, artifact.bytes) : 0
            if (offset === artifact.bytes) {
              onProgress({ profileId, artifactId: artifact.id, fileName, completedBytes: offset, totalBytes: artifact.bytes, profileCompletedBytes: completedBefore + offset, profileTotalBytes: profile.bytes, source, stage: 'verifying' })
            } else {
              onProgress({ profileId, artifactId: artifact.id, fileName, completedBytes: offset, totalBytes: artifact.bytes, profileCompletedBytes: completedBefore + offset, profileTotalBytes: profile.bytes, source, stage: 'downloading' })
              const response = await this.fetcher(source, { headers: offset ? { Range: `bytes=${offset}-` } : {}, redirect: 'follow', signal })
              if (!response.ok || !response.body) throw new Error(`下载返回 HTTP ${response.status}`)
              if (offset && response.status !== 206) { await rm(partial, { force: true }); offset = 0 }
              const file = createWriteStream(partial, { flags: offset ? 'a' : 'w' })
              let completed = offset, lastReport = 0
              const body = Readable.fromWeb(response.body as import('node:stream/web').ReadableStream<Uint8Array>)
              body.on('data', (chunk: Buffer) => {
                completed += chunk.length
                if (Date.now() - lastReport > 400) { lastReport = Date.now(); onProgress({ profileId, artifactId: artifact.id, fileName, completedBytes: completed, totalBytes: artifact.bytes, profileCompletedBytes: completedBefore + completed, profileTotalBytes: profile.bytes, source, stage: 'downloading' }) }
              })
              await pipeline(body, file, { signal })
            }
            if (!existsSync(partial) || statSync(partial).size !== artifact.bytes) throw new Error(`文件大小不符，应为 ${artifact.bytes} 字节`)
            onProgress({ profileId, artifactId: artifact.id, fileName, completedBytes: artifact.bytes, totalBytes: artifact.bytes, profileCompletedBytes: completedBefore + artifact.bytes, profileTotalBytes: profile.bytes, source, stage: 'verifying' })
            if (await sha256(partial, signal) !== artifact.sha256) { await rm(partial, { force: true }); throw new Error('SHA-256 校验失败') }
            await rm(target, { force: true }); await rename(partial, target); lastError = undefined; break
          } catch (error) { lastError = error; if (signal.aborted) throw error }
        }
        if (lastError) throw new Error(`无法下载 ${fileName}：${lastError instanceof Error ? lastError.message : String(lastError)}`)
        completedBefore += artifact.bytes
      }
      await this.writeReceipt(profileId)
      return this.status(profileId)
    } finally { this.installing = false }
  }
}
