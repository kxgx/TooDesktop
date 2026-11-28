// 旧 Electron 侧读取 Rust 写出的 `too-desktop.sqlite`（P2 兼容性证据）。
//
// 只读：用 `node:sqlite`（与 `packages/core/store.ts` 相同的 Node 内置 API）打开库，
// 再导入仓库里的 **真实 TS 契约**（`packages/contracts/index.ts` 的 zod schema）逐项解析：
//   - `settingsSchema.parse(meta.settings)`
//   - `desktopStateSchema.parse(meta['desktop-playback:v1'])`（先按 store.ts:54 清理遗留字段，
//     再用 `settings` 覆盖 wallpaper profile 的设置）
//   - 每行 drafts / revisions 的 `draftSchema.parse(JSON.parse(data))`
// 任何一侧拒绝都会以非零退出码结束，报告里记录实际输出。
//
// 用法（在 apps/desktop-egui 下）：
//   node --experimental-transform-types tools/store-compat-check.mjs <db> \
//     [--source <source.db>] [--fixture <fixture.json>] [--out <evidence.json>]
//
// 需要 Node ≥22.6（type stripping）；本机 Node 22.20 实测可用。

import { readFileSync, writeFileSync } from 'node:fs'
import { DatabaseSync } from 'node:sqlite'

const args = process.argv.slice(2)
const dbPath = args[0]
if (!dbPath) {
  console.error('用法: node --experimental-transform-types tools/store-compat-check.mjs <db> [--source db] [--fixture json] [--out json]')
  process.exit(2)
}
const option = name => {
  const index = args.indexOf(`--${name}`)
  return index >= 0 ? args[index + 1] : undefined
}
const sourcePath = option('source')
const fixturePath = option('fixture')
const outPath = option('out')
const fixture = fixturePath ? JSON.parse(readFileSync(fixturePath, 'utf8')) : undefined

const contracts = await import(new URL('../../../packages/contracts/index.ts', import.meta.url))
const { settingsSchema, desktopStateSchema, draftSchema, generationProjectSchema, generationJobSchema } = contracts

const failures = []
const check = (condition, message) => {
  if (condition) console.log(`  ok   ${message}`)
  else {
    console.error(`  FAIL ${message}`)
    failures.push(message)
  }
}

const db = new DatabaseSync(dbPath, { readOnly: true })
const tables = db.prepare("SELECT name, sql FROM sqlite_master WHERE type='table' ORDER BY name").all()
const tableNames = tables.map(row => row.name)
console.log(`数据库: ${dbPath}`)
console.log(`表: ${tableNames.join(', ')}`)
check(
  JSON.stringify(tableNames) === JSON.stringify(['assets', 'drafts', 'generation_jobs', 'generation_projects', 'meta', 'revisions']),
  '6 张表齐全且与 store.ts 的 DDL 同名'
)

const meta = new Map(db.prepare('SELECT key, value FROM meta').all().map(row => [row.key, row.value]))
console.log(`meta 键: ${[...meta.keys()].sort().join(', ')}`)
check(meta.get('schema') === '7', 'meta.schema == 7（未升版本，旧版可打开）')
check(meta.has('settings'), 'meta.settings 存在')
check(meta.has('desktop-playback:v1'), 'meta.desktop-playback:v1 存在')
check(db.prepare('PRAGMA integrity_check').get().integrity_check === 'ok', 'PRAGMA integrity_check == ok')

if (sourcePath) {
  const source = new DatabaseSync(sourcePath, { readOnly: true })
  const sourceMeta = new Map(source.prepare('SELECT key, value FROM meta').all().map(row => [row.key, row.value]))
  source.close()
  const missing = [...sourceMeta.keys()].filter(key => !meta.has(key))
  check(missing.length === 0, `源库 meta 键全部保留（缺：${missing.join(', ') || '无'}）`)
  // schema 由版本门写 7；settings / desktop-playback:v1 是本次 Rust 受控写改的键。
  const rewritten = new Set(['schema', 'settings', 'desktop-playback:v1'])
  const changed = [...sourceMeta.entries()].filter(([key, value]) => !rewritten.has(key) && meta.get(key) !== value)
  check(changed.length === 0, `源库其它 meta 值未被改写（变化：${changed.map(([key]) => key).join(', ') || '无'}）`)
}

let settings
try {
  settings = settingsSchema.parse(JSON.parse(meta.get('settings')))
  console.log(`settings(zod): volume=${settings.volume} rotationMinutes=${settings.rotationMinutes} reduceMotion=${settings.reduceMotion}`)
  check(true, 'settingsSchema 接受 Rust 写出的 settings')
} catch (error) {
  check(false, `settingsSchema 拒绝 Rust 写出的 settings：${error.message}`)
  process.exit(1)
}

let desktop
try {
  const raw = JSON.parse(meta.get('desktop-playback:v1'))
  delete raw.interactionWidget?.idleAssetIds // store.ts:54 的历史字段清理
  desktop = desktopStateSchema.parse(raw)
  desktop.profiles.wallpaper.settings = settings // store.ts:54 最后一步
  console.log(`desktop(zod): activeMode=${desktop.activeMode} playlists=${desktop.profiles.wallpaper.playlists.length} outfits=${desktop.customOutfits.length}`)
  check(true, 'desktopStateSchema 接受 Rust 写出的桌面状态')
} catch (error) {
  check(false, `desktopStateSchema 拒绝 Rust 写出的桌面状态：${error.message}`)
  process.exit(1)
}

const drafts = db.prepare('SELECT id, data, updated_at FROM drafts ORDER BY updated_at DESC').all()
for (const row of drafts) {
  try {
    draftSchema.parse(JSON.parse(row.data))
    check(true, `draftSchema 接受草稿 ${row.id}`)
  } catch (error) {
    check(false, `draftSchema 拒绝草稿 ${row.id}：${error.message}`)
  }
}
const revisions = db.prepare('SELECT id, event_id, revision, data, published_at FROM revisions ORDER BY rowid DESC').all()
for (const row of revisions) {
  try {
    draftSchema.parse(JSON.parse(row.data))
    check(true, `draftSchema 接受发布版本 ${row.id}（revision=${row.revision}）`)
  } catch (error) {
    check(false, `draftSchema 拒绝发布版本 ${row.id}：${error.message}`)
  }
}
for (const row of db.prepare('SELECT id, data FROM generation_projects').all()) {
  try {
    generationProjectSchema.parse(JSON.parse(row.data))
    check(true, `generationProjectSchema 接受 ${row.id}`)
  } catch (error) {
    check(false, `generationProjectSchema 拒绝 ${row.id}：${error.message}`)
  }
}
for (const row of db.prepare('SELECT id, data FROM generation_jobs').all()) {
  try {
    generationJobSchema.parse(JSON.parse(row.data))
    check(true, `generationJobSchema 接受 ${row.id}`)
  } catch (error) {
    check(false, `generationJobSchema 拒绝 ${row.id}：${error.message}`)
  }
}

// 具体值：证明「旧版能看到同样数据」不是只靠 schema 通过。
if (fixture) {
  check(settings.volume === fixture.volume, `settings.volume == ${fixture.volume}`)
  const playlist = desktop.profiles.wallpaper.playlists.find(item => item.name === fixture.playlistName)
  check(!!playlist, `壁纸列表名「${fixture.playlistName}」可见`)
  check(
    !!playlist?.items.some(item => item.kind === 'asset' && item.id === fixture.assetId),
    `壁纸列表包含 Rust 写入的素材 ${fixture.assetId}`
  )
  check(
    desktop.customOutfits.some(outfit => outfit.id === fixture.customOutfitId && outfit.name === fixture.customOutfitName),
    `自定义装扮「${fixture.customOutfitName}」可见`
  )
  check(
    desktop.outfitAssignments.some(item => item.item.id === fixture.assetId && item.outfitId === fixture.customOutfitId),
    '装扮归属可见'
  )
  check(
    JSON.stringify(desktop.favoriteOutfitIds) === JSON.stringify(fixture.favoriteOutfitIds),
    '收藏装扮一致'
  )
  const draft = db.prepare('SELECT data FROM drafts WHERE id=?').get(fixture.draftId)
  check(!!draft, 'Rust 写入的草稿可见')
  const revision = revisions.find(row => row.event_id === fixture.draftId)
  check(revision?.revision === 1, '发布版本号为 1')
  check(db.prepare('SELECT count(*) AS n FROM assets').get().n === 2, '两个 Rust 写入的素材行可见')
  check(db.prepare('SELECT count(*) AS n FROM assets WHERE id IN (?,?)').get(fixture.assetId, fixture.videoAssetId).n === 2, '素材 id 一致')
}
db.close()

const evidence = {
  database: dbPath,
  source: sourcePath ?? null,
  tables: tableNames,
  schema: meta.get('schema'),
  metaKeys: [...meta.keys()].sort(),
  settings,
  desktopActiveMode: desktop.activeMode,
  playlistNames: desktop.profiles.wallpaper.playlists.map(item => item.name),
  customOutfitIds: desktop.customOutfits.map(item => item.id),
  drafts: drafts.length,
  revisions: revisions.map(row => ({ eventId: row.event_id, revision: row.revision })),
  failures,
}
if (outPath) writeFileSync(outPath, JSON.stringify(evidence, null, 2))
console.log(failures.length ? `\n${failures.length} 项失败` : '\n全部通过：旧 Electron 读取 Rust 写出的库一致')
process.exit(failures.length ? 1 : 0)
