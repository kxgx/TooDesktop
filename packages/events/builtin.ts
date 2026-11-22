import { createReadStream, existsSync, readFileSync } from 'node:fs'
import { readFile, stat } from 'node:fs/promises'
import { createHash } from 'node:crypto'
import { join } from 'node:path'
import { isDeepStrictEqual } from 'node:util'
import { z } from 'zod'
import { draftSchema, type Asset, type EventDraft, type FallAction } from '../contracts/index.ts'
import type { Store } from '../core/store.ts'
import type { EventPackageService } from './archive.ts'
import { createAction } from './animation.ts'
import { repairBuiltinCoordinates } from './builtin-coordinates.ts'
import {ensureFinalBuiltinContent} from '../core/builtin-content.ts'
import defaultChoreography from '../../resources/builtin-events/default-skin-choreography-v1.json'

const mediaHashSchema = z.string().regex(/^[a-f0-9]{64}$/)
const catalogSchema = z.object({ version: z.literal(1), events: z.array(z.object({ id: z.string().uuid(), name: z.string().min(1), file: z.string().regex(/^[a-z0-9-]+\.zip$/), bytes: z.number().int().positive(), sha256: mediaHashSchema, mediaUpgrade: z.object({ version: z.enum(['academy-2k-v1', 'wardrobe-superres-20261010-v1']), previousSha256: z.union([mediaHashSchema, z.array(mediaHashSchema).min(1).max(8)]), sourceId: z.string().uuid().optional() }).strict().optional() }).strict()).min(1) }).strict()
function withoutIds(spec: unknown) { const { id, ...rest } = draftSchema.parse(spec); return { ...rest, actions: rest.actions.map(({ id, ...action }) => action) } }
export function isLegacyBuiltin(spec: EventDraft, assets: Asset[]) {
  if (!assets.some(a => a.id === spec.assetId && a.source === 'sample')) return false
  const base = { id: spec.id, assetId: spec.assetId, durationMs: 6000, fit: 'cover' as const, muted: true }
  const clear = { ...base, name: '桌面清场 · 机制样例', actions: [createAction('show-desktop', 1000), createAction('hide-icons', 2400)] }
  if (isDeepStrictEqual(withoutIds(spec), withoutIds(clear))) return true
  if (spec.id !== '151b7c50-93bd-43ad-809e-f38a874f2b21') return false
  const fall = { ...createAction('icons-fall', 1200), staggerMs: 140, style: 'tumble', seed: 314 } as FallAction
  for (const motion of [undefined, fall.motion]) {
    const animation = { ...base, name: '图标落幕 · 动作样例', actions: [createAction('show-desktop', 0), createAction('show-icons', 200), { ...fall, motion }, createAction('hide-icons', 3800), createAction('show-icons', 4300), createAction('restore-windows', 5000)] }
    if (isDeepStrictEqual(withoutIds(spec), withoutIds(animation))) return true
  }
  return false
}
/**
 * Whether 图零零's built-in videos are present. They are not part of the open-source repository; without them the
 * built-in performances are skipped and outfits hold only what the user adds.
 */
export function builtinMediaPresent(directory: string) {
  try {
    const raw = JSON.parse(readFileSync(join(directory, 'catalog.json'), 'utf8')) as { version?: number; media?: { file: string }[]; events?: { file: string }[] }
    const first = raw.version === 2 ? raw.media?.[0]?.file : raw.events?.[0]?.file
    return !!first && existsSync(join(directory, first))
  } catch { return false }
}
export async function ensureBuiltinEvents(store: Store, importer: EventPackageService, directory: string) {
  const raw=JSON.parse(await readFile(join(directory,'catalog.json'),'utf8'))
  if(raw.version===2)return importer.prepareBuiltinCatalog(async(signal,progress)=>{
    const events=await ensureFinalBuiltinContent(store,directory,(id,kind)=>importer.probeMedia(id,kind),signal,progress)
    signal.throwIfAborted()
    store.repairDefaultSkinChoreography(defaultChoreography.repairs.map(r=>({...r,before:draftSchema.parse(r.before),previous:draftSchema.parse(r.previous),after:draftSchema.parse(r.after)})))
    return events
  })
  const catalog = catalogSchema.parse(raw)
  if (new Set(catalog.events.map(e => e.id)).size !== catalog.events.length) throw Error('内置演出ID重复')
  for (const entry of catalog.events) {
    const installed = store.builtinInstalled(entry.id), upgradeKey = entry.mediaUpgrade && `${entry.mediaUpgrade.version}:${entry.id}`
    if (installed && (!upgradeKey || store.builtinMediaUpgraded(upgradeKey))) continue
    const path = join(directory, entry.file)
    if ((await stat(path)).size !== entry.bytes) throw Error('内置演出包大小不一致：' + entry.name)
    const hash = createHash('sha256'); for await (const bytes of createReadStream(path)) hash.update(bytes)
    if (hash.digest('hex') !== entry.sha256) throw Error('内置演出包校验失败：' + entry.name)
    const result = installed && entry.mediaUpgrade && upgradeKey
      ? await importer.upgradeBuiltin(path, entry.id, entry.name, { key: upgradeKey, previousSha256: entry.mediaUpgrade.previousSha256, expectedSpecId: entry.mediaUpgrade.sourceId })
      : await importer.importBuiltin(path, entry.id, entry.name)
    if (result.cancelled) throw Error('内置演出导入已取消')
  }
  // Retire legacy examples only after every replacement has been installed.
  const assets = store.assets(); store.retireBuiltinSamples(spec => isLegacyBuiltin(spec, assets))
  store.migrateEventCoordinates(repairBuiltinCoordinates)
  return catalog.events
}
