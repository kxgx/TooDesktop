// P5a 作品包 + 编辑纯逻辑的 Node 侧互操作工具（只读 TS / 不修改仓库数据）。
//
// 用法（在 apps/desktop-egui 下）：
//   $env:NODE_OPTIONS=''
//   node --experimental-transform-types --experimental-loader ./tools/p5a-json-loader.mjs `
//     tools/p5a-event-package.mjs fixtures --out-dir tests/fixtures/p5a
//   node ... tools/p5a-event-package.mjs validate <package.zip> `
//     [--out <evidence.json>] [--store-dir <dir>]
//
// 子命令：
// - `fixtures`：用**仓库现有 TS 实现**（`packages/core/store.ts` + `packages/events/archive.ts`）
//   导出两份真实作品包（v1 草稿 / v2 已发布），写入 `tests/fixtures/p5a/`；同时把
//   `editing/` 的纯函数结果写成 `editing-golden.json`（Rust 测试直接读取，测试本身不 spawn）。
// - `validate`：读取任意一份作品包（例如 Rust 导出的），用 zod 同一 schema 与真实
//   `EventPackageService` 导入到全新 Store，断言条目名/长度/SHA-256/编排结构与重新赋 ID；
//   输出证据 JSON（成功退出 0，失败退出 1）。
//
// 说明：
// - 生成新 ID 的编辑函数在 golden 里把「输入里没有的 UUID」统一替换成 `<new>`；Rust 侧
//   用同一规则归一化后再比较（关系级断言另见 Rust 单测）。
// - JSON 对象在写出前按键排序，保证两侧遍历顺序一致。

import { createHash, randomUUID } from 'node:crypto'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { inflateRawSync } from 'node:zlib'

const here = dirname(fileURLToPath(import.meta.url))

const { Store } = await import(new URL('../../../packages/core/store.ts', import.meta.url))
const { EventPackageService } = await import(new URL('../../../packages/events/archive.ts', import.meta.url))
const contracts = await import(new URL('../../../packages/contracts/index.ts', import.meta.url))
const mouseContract = await import(new URL('../../../packages/contracts/mouse.ts', import.meta.url))
const coordinates = await import(new URL('../../../packages/events/coordinates.ts', import.meta.url))
const regionEditing = await import(new URL('../../../packages/events/region-editing.ts', import.meta.url))
const mouseEditing = await import(new URL('../../../packages/events/mouse-editing.ts', import.meta.url))
const mouse = await import(new URL('../../../packages/events/mouse.ts', import.meta.url))
const animation = await import(new URL('../../../packages/events/animation.ts', import.meta.url))
const editing = await import(new URL('../../../packages/events/editing.ts', import.meta.url))
const timeline = await import(new URL('../../../packages/events/timeline.ts', import.meta.url))
const windowPreview = await import(new URL('../../../packages/events/window-preview.ts', import.meta.url))
const video = await import(new URL('../../../packages/events/video.ts', import.meta.url))
const videoEditing = await import(new URL('../../../packages/events/video-editing.ts', import.meta.url))
const builtinCoordinates = await import(new URL('../../../packages/events/builtin-coordinates.ts', import.meta.url))

const { eventPackageSchema, eventPackageV2Schema, draftSchema, eventSpecSchema, windowTimelineIssues } = contracts

const UUID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i
const sha256 = data => createHash('sha256').update(data).digest('hex')
const option = (args, name, fallback) => {
  const index = args.indexOf(`--${name}`)
  return index >= 0 ? args[index + 1] : fallback
}

// ---------------------------------------------------------------------------
// JSON 归一化（对象键排序 / UUID 归一化 / undefined → null）
// ---------------------------------------------------------------------------

function collectUuids(value, into) {
  if (typeof value === 'string') {
    if (UUID_RE.test(value)) into.add(value)
  } else if (Array.isArray(value)) {
    for (const item of value) collectUuids(item, into)
  } else if (value && typeof value === 'object') {
    for (const item of Object.values(value)) collectUuids(item, into)
  }
  return into
}

function canonicalize(value, known = new Set()) {
  if (value === undefined) return null
  if (typeof value === 'string') return UUID_RE.test(value) && !known.has(value) ? '<new>' : value
  if (typeof value === 'number') return Number.isFinite(value) ? value : null
  if (Array.isArray(value)) return value.map(item => canonicalize(item, known))
  if (value && typeof value === 'object') {
    const sorted = {}
    for (const key of Object.keys(value).sort()) {
      sorted[key] = canonicalize(value[key], known)
    }
    return sorted
  }
  return value
}

// ---------------------------------------------------------------------------
// 布局 / 动作 / 草稿夹具（与 Rust 测试共用）
// ---------------------------------------------------------------------------

function rect(x, y, width, height) {
  return { x, y, width, height }
}

const LAYOUTS = {
  single: {
    bounds: rect(0, 0, 2560, 1440),
    primary: rect(0, 0, 2560, 1440),
    displays: [{ bounds: rect(0, 0, 2560, 1440), workArea: rect(0, 0, 2560, 1400), primary: true }],
    iconsVisible: true,
    icons: [
      { id: 'icon-a', name: 'A', x: 100, y: 100, width: 64, height: 80, imageSize: 48 },
      { id: 'icon-b', name: 'B', x: 900, y: 100, width: 64, height: 80, imageSize: 48 },
      { id: 'icon-c', name: 'C', x: 2000, y: 300, width: 64, height: 80, imageSize: 48 },
      { id: 'icon-d', name: 'D', x: 100, y: 900, width: 64, height: 80, imageSize: 48 },
    ],
  },
  dualNegative: {
    bounds: rect(-1920, 0, 4480, 1440),
    primary: rect(0, 0, 2560, 1440),
    displays: [
      { bounds: rect(-1920, 0, 1920, 1440), workArea: rect(-1920, 0, 1920, 1400), primary: false },
      { bounds: rect(0, 0, 2560, 1440), workArea: rect(0, 0, 2560, 1400), primary: true },
    ],
    iconsVisible: true,
    icons: [
      { id: 'icon-a', name: 'A', x: 40, y: 60, width: 64, height: 80, imageSize: 48 },
      { id: 'icon-b', name: 'B', x: 1940, y: 20, width: 70, height: 80, imageSize: 48 },
      { id: 'icon-c', name: 'C', x: 2400, y: 500, width: 64, height: 80, imageSize: 48 },
      { id: 'icon-d', name: 'D', x: 2500, y: 1200, width: 64, height: 80, imageSize: 48 },
    ],
  },
  stacked: {
    bounds: rect(-1920, -200, 4480, 1640),
    primary: rect(0, 0, 2560, 1440),
    displays: [
      { bounds: rect(-1920, -200, 1920, 1640), workArea: rect(-1920, -200, 1920, 1600), primary: false },
      { bounds: rect(0, 0, 2560, 1440), workArea: rect(0, 0, 2560, 1360), primary: true },
    ],
    iconsVisible: false,
    icons: [
      { id: 'icon-a', name: 'A', x: 10, y: 10, width: 64, height: 80, imageSize: 48 },
      { id: 'icon-b', name: 'B', x: 1000, y: 600, width: 64, height: 80, imageSize: 48 },
    ],
  },
}

const U = {
  spec: '11111111-2222-4333-8444-555555555555',
  spec2: '21111111-2222-4333-8444-555555555555',
  assetA: 'aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee',
  assetB: 'bbbbbbbb-bbbb-4ccc-8ddd-eeeeeeeeeeee',
  clip1: 'cccccccc-1111-4222-8333-444444444444',
  clip2: 'cccccccc-2222-4222-8333-444444444444',
  clip3: 'cccccccc-3333-4222-8333-444444444444',
  action1: 'dddddddd-1111-4222-8333-444444444444',
  action2: 'dddddddd-2222-4222-8333-444444444444',
  action3: 'dddddddd-3333-4222-8333-444444444444',
  action4: 'dddddddd-4444-4222-8333-444444444444',
  track1: 'eeeeeeee-1111-4222-8333-444444444444',
  track2: 'eeeeeeee-2222-4222-8333-444444444444',
}

function region(x, y, width, height) {
  return { x, y, width, height }
}

function fall(id, atMs, extra = {}) {
  return {
    id,
    atMs,
    kind: 'icons-fall',
    region: region(0, 0, 1, 1),
    durationMs: 900,
    staggerMs: 70,
    order: 'top-to-bottom',
    style: 'gravity',
    direction: 'down',
    strength: 1,
    seed: 42,
    settleAtBottom: false,
    motion: { preset: 'drop', emitter: 'directional', speed: 0.08, angleDeg: 90, spreadDeg: 8, gravity: 1.65, drag: 0.08, spin: 0.18, restitution: 0.18 },
    ...extra,
  }
}

function mouseAction(id, atMs, durationMs, extra = {}) {
  return {
    id,
    atMs,
    kind: 'mouse-sequence',
    durationMs,
    points: [
      { ms: 0, x: 0.4, y: 0.4, buttons: 0 },
      { ms: Math.round(durationMs * 0.1), x: 0.4, y: 0.4, buttons: 1 },
      { ms: Math.round(durationMs * 0.5), x: 0.6, y: 0.5, buttons: 3 },
      { ms: Math.round(durationMs * 0.8), x: 0.6, y: 0.6, buttons: 0 },
      { ms: durationMs, x: 0.7, y: 0.6, buttons: 0 },
    ],
    ...extra,
  }
}

function baseSpec(extra = {}) {
  return {
    id: U.spec,
    name: 'P5a 编辑',
    assetId: null,
    durationMs: 8000,
    actions: [],
    fit: 'cover',
    muted: true,
    ...extra,
  }
}

const assets = [
  { id: U.assetA, kind: 'video', durationMs: 5000 },
  { id: U.assetB, kind: 'video', durationMs: 5000 },
]

const videoSpec = () =>
  baseSpec({
    videoClips: [
      { id: U.clip1, assetId: U.assetA, atMs: 0, inMs: 0, durationMs: 2000 },
      { id: U.clip2, assetId: U.assetB, atMs: 2000, inMs: 500, durationMs: 2000 },
      { id: U.clip3, assetId: U.assetA, atMs: 4000, inMs: 1000, durationMs: 2000 },
    ],
    videoEditing: { autoJoin: true, tailMs: 0, gapFill: 'hold' },
    actions: [
      { id: U.action1, kind: 'show-desktop', atMs: 0 },
      { id: U.action2, kind: 'hide-icons', atMs: 1500 },
      { id: U.action3, kind: 'show-icons', atMs: 7000 },
    ],
    actionLinks: [{ actionId: U.action2, clipId: U.clip1, sourceMs: 1500 }],
    tracks: [
      { id: U.track1, group: 'icons', name: '图标 I1', locked: false },
      { id: U.track2, group: 'windows', name: '桌面窗口 W1', locked: false },
    ],
  })

// ---------------------------------------------------------------------------
// fixtures：真实 TS 导出两份作品包
// ---------------------------------------------------------------------------

function writeMedia(path, bytes) {
  writeFileSync(path, bytes)
}

async function makeFixtures(outDir) {
  mkdirSync(outDir, { recursive: true })
  const root = mkdtempSync(join(tmpdir(), 'p5a-fixtures-'))
  const metadata = { width: 1280, height: 720, durationMs: 8000, thumbnail: Buffer.from('p5a-thumbnail-bytes') }
  const source = new Store(join(root, 'source'))
  try {
    const fileA = join(root, 'a.mp4')
    const fileB = join(root, 'b.webm')
    writeMedia(fileA, Buffer.concat([Buffer.from('P5A-VIDEO-A'), Buffer.alloc(4096, 7)]))
    writeMedia(fileB, Buffer.concat([Buffer.from('P5A-VIDEO-B'), Buffer.alloc(2048, 9)]))
    const videoA = await source.importFile(fileA, async () => metadata)
    const videoB = await source.importFile(fileB, async () => metadata)

    // v1：没有 videoClips 的旧稿（只打包单素材）。
    const draftSpec = {
      id: randomUUID(),
      name: 'P5a 草稿 / 单素材',
      assetId: videoA.id,
      durationMs: 6000,
      fit: 'contain',
      muted: false,
      actions: [
        { id: randomUUID(), kind: 'show-desktop', atMs: 0 },
        fall(randomUUID(), 500, { coordinateSpace: 'primary', region: region(0, 0, 0.5, 1) }),
        { id: randomUUID(), kind: 'hide-icons', atMs: 3000 },
        { id: randomUUID(), kind: 'show-icons', atMs: 5000 },
        { id: randomUUID(), kind: 'restore-windows', atMs: 5500 },
      ],
      tracks: [
        { id: randomUUID(), group: 'windows', name: '桌面窗口 W1', locked: false },
        { id: randomUUID(), group: 'animation', name: '图标动画 A1', locked: false },
        { id: randomUUID(), group: 'icons', name: '图标显隐 I1', locked: true },
      ],
    }
    source.saveDraft(draftSpec)
    const draftPath = join(outDir, 'draft-v1.toodesktop.zip')
    const draftService = new EventPackageService(
      source,
      { save: async () => draftPath, open: async () => draftPath, probe: async () => metadata },
      '0.1.2',
      () => {}
    )
    await draftService.export('draft', draftSpec.id)
    await draftService.close()

    // v2：多素材/重复引用/裁剪/源帧关联/锁定轨道。
    const publishedSpec = {
      ...videoSpec(),
      id: randomUUID(),
      name: 'P5a 已发布 v2',
      assetId: videoA.id,
      videoClips: [
        { id: randomUUID(), assetId: videoA.id, atMs: 0, inMs: 1000, durationMs: 2000 },
        { id: randomUUID(), assetId: videoB.id, atMs: 2000, inMs: 500, durationMs: 2000 },
        { id: randomUUID(), assetId: videoA.id, atMs: 4000, inMs: 2000, durationMs: 2000 },
      ],
      durationMs: 8000,
      videoEditing: { autoJoin: true, tailMs: 500, gapFill: 'hold' },
      actions: [
        { id: randomUUID(), kind: 'show-desktop', atMs: 0 },
        mouseAction(randomUUID(), 1500, 1000),
        { id: randomUUID(), kind: 'hide-icons', atMs: 3000 },
        fall(randomUUID(), 3200, { motion: { preset: 'explode', emitter: 'radial', speed: 0.65, angleDeg: 0, spreadDeg: 60, gravity: 1.35, drag: 0.16, spin: 1.4, restitution: 0.46 }, style: 'tumble', order: 'center-out', staggerMs: 0 }),
        { id: randomUUID(), kind: 'show-icons', atMs: 6000 },
        { id: randomUUID(), kind: 'restore-windows', atMs: 7000 },
        { id: randomUUID(), kind: 'window-open', atMs: 500, target: 'this-pc', bounds: { x: 0.2, y: 0.15, width: 0.6, height: 0.65 }, durationMs: 1000, easing: 'smooth' },
        { id: randomUUID(), kind: 'window-move', atMs: 4000, target: 'this-pc', bounds: { x: 0.3, y: 0.2, width: 0.5, height: 0.5 }, durationMs: 1000, easing: 'linear' },
      ],
      tracks: [
        { id: randomUUID(), group: 'windows', name: '桌面窗口 W1', locked: false },
        { id: randomUUID(), group: 'this-pc', name: '此电脑 PC1', locked: false },
        { id: randomUUID(), group: 'mouse', name: '鼠标操作 M1', locked: true },
        { id: randomUUID(), group: 'icons', name: '图标显隐 I1', locked: false },
        { id: randomUUID(), group: 'animation', name: '图标动画 A1', locked: false },
      ],
    }
    // 动作关联：鼠标动作落在第一段视频内。
    publishedSpec.actions[1].trackId = publishedSpec.tracks[2].id
    publishedSpec.actions[0].trackId = publishedSpec.tracks[0].id
    publishedSpec.actions[publishedSpec.actions.length - 2].trackId = publishedSpec.tracks[1].id
    publishedSpec.actions[publishedSpec.actions.length - 1].trackId = publishedSpec.tracks[1].id
    publishedSpec.actions[2].trackId = publishedSpec.tracks[3].id
    publishedSpec.actions[4].trackId = publishedSpec.tracks[3].id
    publishedSpec.actions[3].trackId = publishedSpec.tracks[4].id
    publishedSpec.actionLinks = [{ actionId: publishedSpec.actions[1].id, clipId: publishedSpec.videoClips[0].id, sourceMs: 1000 + 1500 }]
    const published = source.publish(publishedSpec)
    const publishedPath = join(outDir, 'published-v2.toodesktop.zip')
    const publishedService = new EventPackageService(
      source,
      { save: async () => publishedPath, open: async () => publishedPath, probe: async () => metadata },
      '0.1.2',
      () => {}
    )
    await publishedService.export('published', published.revisionId)
    await publishedService.close()

    // 结构元数据（供 Rust 断言逐项结构一致）。
    const describe = path => {
      const zipBytes = readFileSync(path)
      const manifest = JSON.parse(extractManifest(zipBytes))
      const schema = manifest.version === 1 ? eventPackageSchema : eventPackageV2Schema
      return {
        file: path.split(/[\\/]/).pop(),
        bytes: zipBytes.length,
        sha256: sha256(zipBytes),
        manifest,
        zod: schema.safeParse(manifest).success,
        expectedEntries: (manifest.version === 1
          ? ['manifest.json', ...(manifest.media ? [manifest.media.file, 'preview.png'] : [])]
          : ['manifest.json', ...manifest.media.flatMap(item => [item.file, item.preview])]).sort(),
      }
    }

    const fixtures = {
      generator: 'apps/desktop-egui/tools/p5a-event-package.mjs',
      appVersion: '0.1.2',
      media: { width: 1280, height: 720, durationMs: 8000, thumbnailBytes: metadata.thumbnail.length },
      draftV1: describe(draftPath),
      publishedV2: describe(publishedPath),
    }
    writeFileSync(join(outDir, 'fixtures.json'), JSON.stringify(fixtures, null, 2))
    console.log(`fixtures: ${outDir}`)
    console.log(JSON.stringify({ draftV1: fixtures.draftV1.expectedEntries, publishedV2: fixtures.publishedV2.expectedEntries }, null, 2))
  } finally {
    source.close()
    rmSync(root, { recursive: true, force: true })
  }
}

// 从 ZIP 里抽出 manifest.json（只读、无外部依赖：本地文件头 + deflate/stored）。
function extractManifest(bytes) {
  let end = -1
  for (let index = bytes.length - 22; index >= Math.max(0, bytes.length - 65558); index--) {
    if (bytes.readUInt32LE(index) === 0x06054b50) { end = index; break }
  }
  if (end < 0) throw new Error('不是 ZIP（找不到 EOCD）')
  const count = bytes.readUInt16LE(end + 10)
  let offset = bytes.readUInt32LE(end + 16)
  for (let index = 0; index < count; index++) {
    if (bytes.readUInt32LE(offset) !== 0x02014b50) throw new Error('中央目录损坏')
    const flags = bytes.readUInt16LE(offset + 8)
    const method = bytes.readUInt16LE(offset + 10)
    const compressed = bytes.readUInt32LE(offset + 20)
    const uncompressed = bytes.readUInt32LE(offset + 24)
    const nameLength = bytes.readUInt16LE(offset + 28)
    const extraLength = bytes.readUInt16LE(offset + 30)
    const commentLength = bytes.readUInt16LE(offset + 32)
    const localHeader = bytes.readUInt32LE(offset + 42)
    const name = bytes.subarray(offset + 46, offset + 46 + nameLength).toString('utf8')
    if (name === 'manifest.json') {
      if ((flags & 1) !== 0) throw new Error('manifest 被加密')
      const localNameLength = bytes.readUInt16LE(localHeader + 26)
      const localExtraLength = bytes.readUInt16LE(localHeader + 28)
      const start = localHeader + 30 + localNameLength + localExtraLength
      const raw = bytes.subarray(start, start + compressed)
      if (uncompressed !== undefined && method === 0) return raw.toString('utf8')
      if (method === 8) return inflateRawSync(raw).toString('utf8')
      throw new Error(`不支持的压缩方式 ${method}`)
    }
    offset += 46 + nameLength + extraLength + commentLength
  }
  throw new Error('缺少 manifest.json')
}

// ---------------------------------------------------------------------------
// validate：用真实 EventPackageService 导入任意作品包
// ---------------------------------------------------------------------------

async function validate(packagePath, evidencePath, storeDir) {
  const root = storeDir || mkdtempSync(join(tmpdir(), 'p5a-validate-'))
  const temporary = !storeDir
  const results = []
  const check = (condition, message) => {
    results.push({ ok: Boolean(condition), message })
    if (!condition) console.error(`  FAIL ${message}`)
    else console.log(`  ok   ${message}`)
  }
  const metadata = { width: 1280, height: 720, durationMs: 8000, thumbnail: Buffer.from('p5a-validate-thumb') }
  const target = new Store(join(root, 'target'))
  let manifest = null
  try {
    const bytes = readFileSync(packagePath)
    const raw = JSON.parse(extractManifest(bytes))
    manifest = raw
    const schema = raw.version === 1 ? eventPackageSchema : eventPackageV2Schema
    const parsed = schema.safeParse(raw)
    check(parsed.success, `zod ${raw.version === 1 ? 'eventPackageSchema' : 'eventPackageV2Schema'} 接受清单`)
    if (!parsed.success) {
      console.error(parsed.error.issues)
      return finish(root, temporary, results, evidencePath, { packagePath, manifest: raw, checks: results, imported: null })
    }
    const data = parsed.data
    const media = Array.isArray(data.media) ? data.media : data.media ? [{ ...data.media, preview: 'preview.png' }] : []
    check(media.every(item => sha256(readZipEntry(bytes, item.file)) === item.sha256), '每个媒体条目的 SHA-256 与清单一致')
    check(media.every(item => readZipEntry(bytes, item.preview).length === item.previewBytes), '每个预览条目的字节数与清单一致')

    let opened = 0
    const service = new EventPackageService(
      target,
      {
        save: async () => undefined,
        open: async () => packagePath,
        probe: async () => { opened++; return metadata },
      },
      '0.1.2',
      () => {}
    )
    const imported = await service.import()
    await service.close()
    check(imported.cancelled === false, 'EventPackageService.import 未取消')
    check(opened === media.length, `逐份探测素材（${opened}/${media.length}）`)
    const drafts = target.drafts()
    check(drafts.length === 1, '导入后恰好 1 个草稿')
    const spec = drafts[0]?.spec
    check(spec && spec.id !== data.spec.id, '草稿 id 已重建')
    check(spec?.actions?.every(action => !data.spec.actions.some(old => old.id === action.id)), '动作 id 全部重建')
    if (data.spec.tracks?.length) {
      check(spec.tracks.length === data.spec.tracks.length && spec.tracks.every(track => !data.spec.tracks.some(old => old.id === track.id)), '轨道 id 全部重建')
    }
    if (data.spec.videoClips?.length) {
      check(spec.videoClips.length === data.spec.videoClips.length, '片段数量一致')
      check(spec.videoClips.every(clip => !data.spec.videoClips.some(old => old.id === clip.id)), '片段 id 全部重建')
      const refs = new Set(spec.videoClips.map(clip => clip.assetId))
      check(refs.size === media.length, '按素材去重后的引用数量一致')
      check(spec.videoClips.map(({ id, assetId, ...rest }) => rest).every((clip, index) => JSON.stringify(clip) === JSON.stringify((({ id, assetId, ...rest }) => rest)(data.spec.videoClips[index]))), '片段时间/裁剪原样保留')
      for (const link of spec.actionLinks || []) {
        const action = spec.actions.find(item => item.id === link.actionId)
        const clip = spec.videoClips.find(item => item.id === link.clipId)
        check(Boolean(action && clip), '源帧关联指向重建后的动作/片段')
        if (action && clip) check(action.atMs === clip.atMs + link.sourceMs - clip.inMs, '源帧关联时间自洽')
      }
    }
    if (data.source === 'published') {
      check(target.published().length >= 1, 'published 包生成本机发布版本')
      check(eventSpecSchema.safeParse(spec).success, '导入后的编排仍满足 eventSpecSchema')
    } else {
      check(draftSchema.safeParse(spec).success, '导入后的草稿仍满足 draftSchema')
    }
    check(target.assets().length === media.length, `素材行数量一致（${target.assets().length}/${media.length}）`)
    for (const item of media) {
      const asset = target.assets().find(candidate => candidate.name === item.name)
      check(Boolean(asset), `素材「${item.name}」可读`)
      if (asset) check(readFileSync(target.assetPath(asset.id)).length === item.bytes, `素材「${item.name}」字节数一致`)
    }
    return finish(root, temporary, results, evidencePath, {
      packagePath,
      manifest: { ...raw, spec: undefined },
      specIdOriginal: data.spec.id,
      specIdImported: spec?.id,
      checks: results,
      imported: { drafts: drafts.length, published: target.published().length, assets: target.assets().length, opened },
    })
  } finally {
    target.close()
  }
}

function finish(root, temporary, results, evidencePath, evidence) {
  // 临时 SQLite 由 Store 连接持有，等 finally 里 close 之后再清理（进程退出时兜底）。
  if (temporary) process.once('exit', () => { try { rmSync(root, { recursive: true, force: true }) } catch {} })
  const failures = results.filter(item => !item.ok)
  if (evidencePath) writeFileSync(evidencePath, JSON.stringify({ ...evidence, failures: failures.map(item => item.message) }, null, 2))
  console.log(failures.length ? `\n${failures.length} 项失败` : '\n全部通过：TS 侧接受并导入了该作品包')
  process.exitCode = failures.length ? 1 : 0
}

// 读取 ZIP 中某个条目的原始解压字节（stored/deflate）。
function readZipEntry(bytes, name) {
  const eocd = (() => {
    for (let index = bytes.length - 22; index >= Math.max(0, bytes.length - 65558); index--) {
      if (bytes.readUInt32LE(index) === 0x06054b50) return index
    }
    throw new Error('不是 ZIP（找不到 EOCD）')
  })()
  const count = bytes.readUInt16LE(eocd + 10)
  let offset = bytes.readUInt32LE(eocd + 16)
  for (let index = 0; index < count; index++) {
    if (bytes.readUInt32LE(offset) !== 0x02014b50) throw new Error('中央目录损坏')
    const method = bytes.readUInt16LE(offset + 10)
    const compressed = bytes.readUInt32LE(offset + 20)
    const nameLength = bytes.readUInt16LE(offset + 28)
    const extraLength = bytes.readUInt16LE(offset + 30)
    const commentLength = bytes.readUInt16LE(offset + 32)
    const localHeader = bytes.readUInt32LE(offset + 42)
    const entryName = bytes.subarray(offset + 46, offset + 46 + nameLength).toString('utf8')
    if (entryName === name) {
      const localNameLength = bytes.readUInt16LE(localHeader + 26)
      const localExtraLength = bytes.readUInt16LE(localHeader + 28)
      const start = localHeader + 30 + localNameLength + localExtraLength
      const raw = bytes.subarray(start, start + compressed)
      if (method === 0) return raw
      if (method === 8) return inflateRawSync(raw)
      throw new Error(`不支持的压缩方式 ${method}`)
    }
    offset += 46 + nameLength + extraLength + commentLength
  }
  throw new Error(`缺少条目 ${name}`)
}

// ---------------------------------------------------------------------------
// golden：从 TS 纯函数推导期望值
// ---------------------------------------------------------------------------

function capture(fn) {
  try {
    return { ok: true, value: fn() }
  } catch (error) {
    return { ok: false, error: error instanceof Error ? error.message : String(error) }
  }
}

function makeGolden() {
  const cases = []
  const add = (fn, input, output) => {
    const known = collectUuids(input, new Set())
    cases.push({ fn, input: canonicalize(input, known), output: canonicalize(output, known) })
  }
  // 坐标换算
  const coordinateCases = [
    { action: { kind: 'force-field', region: region(0, 0, 1, 1) }, desktop: LAYOUTS.dualNegative },
    { action: { kind: 'icons-fall', region: region(0.1, 0.2, 0.3, 0.4), coordinateSpace: 'primary' }, desktop: LAYOUTS.dualNegative },
    { action: { kind: 'icons-fall', region: region(0.5, 0, 0.5, 1), coordinateSpace: 'desktop' }, desktop: LAYOUTS.stacked },
    { action: { kind: 'force-field', region: region(0, 0.25, 0.5, 0.5), coordinateSpace: 'primary' }, desktop: LAYOUTS.stacked },
  ]
  add('region_bounds', { cases: coordinateCases }, coordinateCases.map(item => coordinates.regionBounds(item.action, item.desktop)))
  add('desktop_region', { cases: coordinateCases }, coordinateCases.map(item => coordinates.desktopRegion(item.action, item.desktop)))
  add('resolve_region_action', { cases: coordinateCases }, coordinateCases.map(item => coordinates.resolveRegionAction(item.action, item.desktop)))

  // 旧内置坐标修复
  const builtinSpec = id => ({
    id,
    actions: [
      {
        id: U.action1, atMs: 4734, trackId: U.track1, kind: 'force-field', durationMs: 1000,
        region: region(0.5, 0, 0.5, 1), shape: 'rectangle', forceType: 'repel', strength: 4,
        angleDeg: 0, center: { x: 0.5, y: 0.5 }, feather: 0.2, damping: 4,
      },
    ],
  })
  const builtinCases = [
    { spec: builtinSpec('8f7330c1-6669-45c4-b5bf-4fa35ac0d3c3') },
    { spec: builtinSpec('50cae988-7b70-441d-9484-e08df837dd59') },
    { spec: builtinSpec('39550603-81b5-4566-8dc7-18a7b77bda54') },
    { spec: builtinSpec('ffffffff-6669-45c4-b5bf-4fa35ac0d3c3') },
  ]
  add('repair_builtin_coordinates', { cases: builtinCases }, builtinCases.map(item => builtinCoordinates.repairBuiltinCoordinates(item.spec)))

  // 区域编辑
  const viewCases = [
    { bounds: LAYOUTS.dualNegative.bounds, view: LAYOUTS.dualNegative.primary },
    { bounds: LAYOUTS.stacked.bounds, view: LAYOUTS.stacked.primary },
    { bounds: LAYOUTS.single.bounds, view: LAYOUTS.single.bounds },
  ]
  add('view_region', { cases: viewCases }, viewCases.map(item => regionEditing.viewRegion(item.bounds, item.view)))
  const initialCases = [
    { desktop: LAYOUTS.single, view: LAYOUTS.single.primary },
    { desktop: LAYOUTS.dualNegative, view: LAYOUTS.dualNegative.primary },
    { desktop: LAYOUTS.dualNegative, view: LAYOUTS.dualNegative.bounds },
    { desktop: LAYOUTS.stacked, view: LAYOUTS.stacked.primary },
  ]
  add('initial_region', { cases: initialCases }, initialCases.map(item => regionEditing.initialRegion(item.desktop, item.view)))
  const transformCases = []
  for (const handle of ['move', 'n', 's', 'e', 'w', 'nw', 'ne', 'sw', 'se']) {
    for (const delta of [-2, -0.1, 0, 0.1, 2]) {
      transformCases.push({ region: region(0.2, 0.3, 0.4, 0.5), handle, dx: delta, dy: -delta, minWidth: 0.001, minHeight: 0.001 })
    }
  }
  transformCases.push({ region: region(0.05, 0.05, 0.05, 0.05), handle: 'se', dx: -2, dy: -2, minWidth: 0.02, minHeight: 0.02 })
  add('transform_region', { cases: transformCases }, transformCases.map(item => regionEditing.transformRegion(item.region, item.handle, item.dx, item.dy, item.minWidth, item.minHeight)))

  // 鼠标
  const mouseActions = [
    mouseAction(U.action1, 500, 1000),
    { ...mouseAction(U.action2, 0, 400), points: [{ ms: 0, x: 0.4, y: 0.4, buttons: 0 }, { ms: 100, x: 0.4, y: 0.4, buttons: 1 }, { ms: 200, x: 0.4, y: 0.4, buttons: 0 }, { ms: 400, x: 0.4, y: 0.4, buttons: 0 }] },
    { ...mouseAction(U.action3, 0, 1000), points: [{ ms: 0, x: 0.4, y: 0.4, buttons: 0 }, { ms: 100, x: 0.5, y: 0.5, buttons: 2 }, { ms: 1000, x: 0.5, y: 0.5, buttons: 0 }] },
  ]
  add('mouse_action_name', { cases: mouseActions.map(action => ({ action })) }, mouseActions.map(action => mouseEditing.mouseActionName(action)))
  add('move_mouse_anchor', {
    cases: [
      { points: mouseActions[0].points, index: 1, x: 0.5, y: 0.5 },
      { points: mouseActions[1].points, index: 2, x: 0.2, y: 0.2 },
    ],
  }, [
    mouseEditing.moveMouseAnchor(mouseActions[0].points, 1, { x: 0.5, y: 0.5 }),
    mouseEditing.moveMouseAnchor(mouseActions[1].points, 2, { x: 0.2, y: 0.2 }),
  ])
  add('insert_mouse_point', {
    cases: [
      { action: mouseActions[0], index: 0 },
      { action: mouseActions[0], index: 3 },
      { action: mouseActions[0], index: 9 },
    ],
  }, [
    mouseEditing.insertMousePoint(mouseActions[0], 0),
    mouseEditing.insertMousePoint(mouseActions[0], 3),
    mouseEditing.insertMousePoint(mouseActions[0], 9),
  ])
  add('retime_mouse', {
    cases: [
      { action: mouseActions[0], durationMs: 500 },
      { action: mouseActions[0], durationMs: 2500 },
    ],
  }, [
    mouse.retimeMouse(mouseActions[0], 500),
    mouse.retimeMouse(mouseActions[0], 2500),
  ])
  add('drag_starts', {
    cases: [
      { points: mouseActions[0].points, width: 2560, height: 1440 },
      { points: mouseActions[1].points, width: 2560, height: 1440 },
      { points: mouseActions[0].points, width: 1, height: 1 },
    ],
  }, [
    mouse.dragStarts(mouseActions[0].points, 2560, 1440),
    mouse.dragStarts(mouseActions[1].points, 2560, 1440),
    mouse.dragStarts(mouseActions[0].points, 1, 1),
  ])
  const issueActionSets = [
    [mouseAction(U.action1, 500, 1000)],
    [mouseAction(U.action1, 500, 1000), mouseAction(U.action2, 1000, 1000)],
    [{ ...mouseAction(U.action3, 0, 1000), points: [{ ms: 0, x: 0.5, y: 0.5, buttons: 0 }, { ms: 900, x: 0.5, y: 0.5, buttons: 1 }] }],
    [{ ...mouseAction(U.action3, 0, 1000), points: [{ ms: 10, x: 0.5, y: 0.5, buttons: 0 }, { ms: 1000, x: 0.5, y: 0.5, buttons: 0 }] }],
    [mouseAction(U.action1, 6000, 1000), mouseAction(U.action2, 7000, 2000)],
  ]
  add('mouse_sequence_issues', { cases: issueActionSets.map(actions => ({ actions, durationMs: 8000 })) }, issueActionSets.map(actions => mouseContract.mouseSequenceIssues(actions, 8000)))

  // 排序 / 选中 / 跨度
  const mixedActions = [
    { id: U.action1, kind: 'hide-icons', atMs: 200 },
    fall(U.action2, 100, { order: 'center-out', seed: 7 }),
    mouseAction(U.action3, 100, 1000),
    fall(U.action4, 900, { order: 'random', seed: 99, staggerMs: 30 }),
  ]
  add('sorted_actions', { cases: [{ actions: mixedActions }] }, [animation.sortedActions(mixedActions)])
  const selectedCases = [
    { action: fall(U.action1, 0, { order: 'center-out', seed: 42 }), desktop: LAYOUTS.single },
    { action: fall(U.action2, 0, { order: 'left-to-right', seed: 42 }), desktop: LAYOUTS.single },
    { action: fall(U.action3, 0, { order: 'random', seed: 7 }), desktop: LAYOUTS.dualNegative },
    { action: fall(U.action4, 0, { order: 'center-out', seed: 42, coordinateSpace: 'primary', region: region(0, 0, 0.5, 0.5) }), desktop: LAYOUTS.dualNegative },
    { action: fall(U.action4, 0, { order: 'bottom-to-top', seed: 42, region: region(0.5, 0.5, 0.5, 0.5) }), desktop: LAYOUTS.stacked },
  ]
  add('selected_icons', { cases: selectedCases }, selectedCases.map(item => animation.selectedIcons(item.action, item.desktop).map(icon => icon.id)))
  const spanCases = [
    { action: fall(U.action1, 0), desktop: LAYOUTS.single },
    { action: fall(U.action2, 0, { staggerMs: 0 }), desktop: LAYOUTS.single },
    { action: fall(U.action3, 0), desktop: null },
    { action: mouseAction(U.action4, 0, 1200), desktop: LAYOUTS.single },
    { action: { id: U.action1, kind: 'window-move', atMs: 0, durationMs: 700 }, desktop: LAYOUTS.single },
    { action: { id: U.action2, kind: 'show-icons', atMs: 0 }, desktop: LAYOUTS.single },
  ]
  add('action_span', { cases: spanCases }, spanCases.map(item => animation.actionSpan(item.action, item.desktop ?? undefined)))

  // 时间线行 / 示例编排 / 新动作
  add('timeline_rows', { cases: [{ actions: mixedActions, desktop: LAYOUTS.single }, { actions: [], desktop: null }] }, [
    editing.timelineRows(mixedActions, LAYOUTS.single),
    editing.timelineRows([], undefined),
  ])
  const starterCases = [
    { durationMs: 8000, desktop: LAYOUTS.single },
    { durationMs: 30000, desktop: LAYOUTS.dualNegative },
    { durationMs: 500, desktop: null },
  ]
  add('starter_actions', { cases: starterCases }, starterCases.map(item => editing.starterActions(item.durationMs, item.desktop ?? undefined)))
  add('fit_new_action', {
    cases: [
      { kind: 'icons-fall', cursor: 1000, duration: 8000, desktop: LAYOUTS.single },
      { kind: 'icons-fall', cursor: 7900, duration: 8000, desktop: LAYOUTS.single },
      { kind: 'force-field', cursor: 7500, duration: 8000, desktop: LAYOUTS.single },
      { kind: 'mouse-sequence', cursor: 1000, duration: 8000, desktop: LAYOUTS.single },
      { kind: 'show-icons', cursor: 7999, duration: 8000, desktop: LAYOUTS.single },
      { kind: 'icons-fall', cursor: 7900, duration: 8000, desktop: null },
      { kind: 'icons-fall', cursor: 7999, duration: 8000, desktop: LAYOUTS.single },
    ],
  }, [
    capture(() => editing.fitNewAction('icons-fall', 1000, 8000, LAYOUTS.single)),
    capture(() => editing.fitNewAction('icons-fall', 7900, 8000, LAYOUTS.single)),
    capture(() => editing.fitNewAction('force-field', 7500, 8000, LAYOUTS.single)),
    capture(() => editing.fitNewAction('mouse-sequence', 1000, 8000, LAYOUTS.single)),
    capture(() => editing.fitNewAction('show-icons', 7999, 8000, LAYOUTS.single)),
    capture(() => editing.fitNewAction('icons-fall', 7900, 8000, undefined)),
    capture(() => editing.fitNewAction('icons-fall', 7999, 8000, LAYOUTS.single)),
  ])
  // 时序问题
  const sequenceCases = [
    { spec: baseSpec({ actions: [fall(U.action1, 1000), { id: U.action2, kind: 'hide-icons', atMs: 2000 }] }), desktop: LAYOUTS.single },
    { spec: baseSpec({ actions: [{ id: U.action1, kind: 'hide-icons', atMs: 0 }, fall(U.action2, 100)] }), desktop: LAYOUTS.single },
    { spec: baseSpec({ actions: [fall(U.action1, 9000)] }), desktop: LAYOUTS.single },
    { spec: baseSpec({ actions: [{ id: U.action1, kind: 'window-close', atMs: 0, target: 'this-pc', durationMs: 500, bounds: { x: 0, y: 0, width: 0.5, height: 0.5 }, easing: 'linear' }] }), desktop: LAYOUTS.single },
  ]
  add('sequence_issues', { cases: sequenceCases }, sequenceCases.map(item => editing.sequenceIssues(item.spec, item.desktop)))
  add('window_timeline_issues', {
    cases: [
      { actions: [{ id: U.action1, kind: 'window-open', atMs: 500 }] },
      { actions: [{ id: U.action1, kind: 'window-move', atMs: 0, durationMs: 200 }, { id: U.action2, kind: 'window-open', atMs: 500 }] },
      { actions: [{ id: U.action1, kind: 'window-open', atMs: 500 }, { id: U.action2, kind: 'window-close', atMs: 1000 }, { id: U.action3, kind: 'window-maximize', atMs: 2000 }] },
    ],
  }, [
    windowTimelineIssues([{ id: U.action1, kind: 'window-open', atMs: 500 }]),
    windowTimelineIssues([{ id: U.action1, kind: 'window-move', atMs: 0, durationMs: 200 }, { id: U.action2, kind: 'window-open', atMs: 500 }]),
    windowTimelineIssues([{ id: U.action1, kind: 'window-open', atMs: 500 }, { id: U.action2, kind: 'window-close', atMs: 1000 }, { id: U.action3, kind: 'window-maximize', atMs: 2000 }]),
  ])
  // 窗口预览
  const windowActions = [
    { id: U.action1, kind: 'window-open', atMs: 0, target: 'this-pc', bounds: { x: 0.2, y: 0.15, width: 0.6, height: 0.65 }, durationMs: 1000, easing: 'smooth' },
    { id: U.action2, kind: 'window-move', atMs: 1000, target: 'this-pc', bounds: { x: 0.4, y: 0.15, width: 0.6, height: 0.65 }, durationMs: 1000, easing: 'smooth' },
    { id: U.action3, kind: 'window-maximize', atMs: 2500, target: 'this-pc', bounds: { x: 0, y: 0, width: 1, height: 1 }, durationMs: 200, easing: 'linear' },
    { id: U.action4, kind: 'window-restore', atMs: 3000, target: 'this-pc', bounds: { x: 0.2, y: 0.15, width: 0.6, height: 0.65 }, durationMs: 200, easing: 'linear' },
    { id: U.action1, kind: 'window-close', atMs: 4000, target: 'this-pc', bounds: { x: 0.2, y: 0.15, width: 0.6, height: 0.65 }, durationMs: 200, easing: 'linear' },
  ]
  const times = [0, 500, 1500, 2500, 2600, 3000, 3500, 4200]
  add('window_preview', { cases: times.map(time => ({ actions: windowActions, time })) }, times.map(time => windowPreview.windowPreview(windowActions, time)))

  // overlaps / group / place / normalize / snap
  add('overlaps', {
    cases: [
      { a: fall(U.action1, 0, { durationMs: 900 }), b: { id: U.action2, kind: 'show-icons', atMs: 300 }, desktop: LAYOUTS.single },
      { a: fall(U.action1, 0, { durationMs: 900 }), b: { id: U.action2, kind: 'show-icons', atMs: 1000 }, desktop: LAYOUTS.single },
      { a: mouseAction(U.action1, 0, 1000), b: { id: U.action2, kind: 'hide-icons', atMs: 500 }, desktop: LAYOUTS.single },
      { a: { id: U.action1, kind: 'show-icons', atMs: 0 }, b: { id: U.action2, kind: 'hide-icons', atMs: 0 }, desktop: LAYOUTS.single },
    ],
  }, [
    timeline.overlaps(fall(U.action1, 0, { durationMs: 900 }), { id: U.action2, kind: 'show-icons', atMs: 300 }, LAYOUTS.single),
    timeline.overlaps(fall(U.action1, 0, { durationMs: 900 }), { id: U.action2, kind: 'show-icons', atMs: 1000 }, LAYOUTS.single),
    timeline.overlaps(mouseAction(U.action1, 0, 1000), { id: U.action2, kind: 'hide-icons', atMs: 500 }, LAYOUTS.single),
    timeline.overlaps({ id: U.action1, kind: 'show-icons', atMs: 0 }, { id: U.action2, kind: 'hide-icons', atMs: 0 }, LAYOUTS.single),
  ])
  add('group_for', { cases: mixedActions.map(action => ({ action })) }, mixedActions.map(action => timeline.groupFor(action)))
  const draftBase = { ...baseSpec(), tracks: [{ id: U.track1, group: 'icons', name: '图标显隐 I1', locked: false }], actions: [{ id: U.action1, kind: 'hide-icons', atMs: 0, trackId: U.track1 }] }
  const placeCases = [
    { draft: draftBase, action: { id: U.action2, kind: 'show-icons', atMs: 100 }, desktop: LAYOUTS.single, preferred: null, forceNew: false },
    { draft: draftBase, action: { id: U.action2, kind: 'show-icons', atMs: 100 }, desktop: LAYOUTS.single, preferred: U.track1, forceNew: false },
    { draft: draftBase, action: { id: U.action2, kind: 'icons-fall', atMs: 100 }, desktop: LAYOUTS.single, preferred: null, forceNew: true },
    { draft: { ...draftBase, actions: [] }, action: { id: U.action3, kind: 'window-open', atMs: 0 }, desktop: LAYOUTS.single, preferred: null, forceNew: false },
  ]
  add('place_action', { cases: placeCases }, placeCases.map(item => timeline.placeAction(item.draft, item.action, item.desktop, item.preferred ?? undefined, item.forceNew)))
  const normalizeCases = [
    { draft: { ...baseSpec(), tracks: [{ id: U.track1, group: 'windows', name: '桌面窗口 W1', locked: false }, { id: U.track1, group: 'windows', name: '重复', locked: false }], actions: [{ id: U.action1, kind: 'hide-icons', atMs: 300, trackId: U.track1 }, { id: U.action2, kind: 'show-icons', atMs: 100 }, { id: U.action3, kind: 'show-desktop', atMs: 0, trackId: U.track1 }] }, desktop: LAYOUTS.single },
    { draft: { ...baseSpec(), actions: [{ id: U.action1, kind: 'show-desktop', atMs: 0 }, { id: U.action2, kind: 'restore-windows', atMs: 5000 }] }, desktop: null },
  ]
  add('normalize_timeline', { cases: normalizeCases }, normalizeCases.map(item => timeline.normalizeTimeline(item.draft, item.desktop ?? undefined)))
  add('snap_time', {
    cases: [
      { value: 97, edges: [0, 100, 240], threshold: 8 },
      { value: 50, edges: [0, 100], threshold: 8 },
      { value: 50, edges: [40, 60], threshold: 10 },
      { value: 123.4, edges: [], threshold: 10 },
    ],
  }, [
    timeline.snapTime(97, [0, 100, 240], 8),
    timeline.snapTime(50, [0, 100], 8),
    timeline.snapTime(50, [40, 60], 10),
    timeline.snapTime(123.4, [], 10),
  ])
  // create_action / create_mouse_tool
  const kinds = ['force-field', 'mouse-sequence', 'window-open', 'window-close', 'window-move', 'window-minimize', 'window-maximize', 'window-restore', 'icons-fall', 'hide-icons', 'show-icons', 'show-desktop', 'restore-windows']
  add('create_action', { cases: kinds.map(kind => ({ kind, atMs: 1234 })) }, kinds.map(kind => animation.createAction(kind, 1234)))
  const toolCases = ['move', 'left', 'right', 'double', 'drag', 'chord'].flatMap(tool => [
    { tool, atMs: 500, availableMs: 5000, desktop: LAYOUTS.single },
    { tool, atMs: 500, availableMs: 300, desktop: LAYOUTS.dualNegative },
    { tool, atMs: 0, availableMs: 150, desktop: LAYOUTS.single },
  ])
  add('create_mouse_tool', { cases: toolCases }, toolCases.map(item => capture(() => mouseEditing.createMouseTool(item.tool, item.atMs, item.availableMs, item.desktop))))

  // 视频纯函数
  const videoCases = [
    { spec: videoSpec() },
    { spec: baseSpec({ assetId: U.assetA }) },
    { spec: baseSpec({ videoClips: [], assetId: U.assetB }) },
  ]
  add('video_clips', { cases: videoCases }, videoCases.map(item => video.videoClips(item.spec)))
  add('video_asset_ids', { cases: videoCases }, videoCases.map(item => video.videoAssetIds(item.spec)))
  add('video_editing', { cases: videoCases }, videoCases.map(item => videoEditing.videoEditing(item.spec)))
  add('video_end', { cases: videoCases }, videoCases.map(item => videoEditing.videoEnd(item.spec)))
  add('content_end', { cases: [videoSpec(), baseSpec({ assetId: U.assetA })].map(spec => ({ spec, desktop: LAYOUTS.single })) }, [videoEditing.contentEnd(videoSpec(), LAYOUTS.single), videoEditing.contentEnd(baseSpec({ assetId: U.assetA }), LAYOUTS.single)])
  add('fit_content', {
    cases: [
      { spec: videoSpec(), desktop: LAYOUTS.single },
      { spec: { ...videoSpec(), videoEditing: { autoJoin: false, tailMs: 30000, gapFill: 'black' } }, desktop: LAYOUTS.single },
      { spec: baseSpec({ assetId: U.assetA }), desktop: LAYOUTS.single },
    ],
  }, [
    capture(() => videoEditing.fitContent(videoSpec(), LAYOUTS.single)),
    capture(() => videoEditing.fitContent({ ...videoSpec(), videoEditing: { autoJoin: false, tailMs: 30000, gapFill: 'black' } }, LAYOUTS.single)),
    capture(() => videoEditing.fitContent(baseSpec({ assetId: U.assetA }), LAYOUTS.single)),
  ])
  add('with_video_clips', {
    cases: [
      { spec: videoSpec(), clips: [...videoSpec().videoClips].reverse() },
      { spec: baseSpec({ assetId: U.assetA }), clips: [{ id: U.clip1, assetId: U.assetA, atMs: 1000, inMs: 500, durationMs: 2000 }] },
      { spec: videoSpec(), clips: [] },
    ],
  }, [
    video.withVideoClips(videoSpec(), [...videoSpec().videoClips].reverse()),
    video.withVideoClips(baseSpec({ assetId: U.assetA }), [{ id: U.clip1, assetId: U.assetA, atMs: 1000, inMs: 500, durationMs: 2000 }]),
    video.withVideoClips(videoSpec(), []),
  ])
  const videoTimes = [0, 500, 1999, 2000, 4000, 6000, 7999, 8000]
  add('video_at', { cases: videoTimes.map(ms => ({ spec: videoSpec(), ms })) }, videoTimes.map(ms => video.videoAt(videoSpec(), ms)))
  add('video_frame_at', {
    cases: [...videoTimes.map(ms => ({ spec: videoSpec(), ms })), { spec: { ...videoSpec(), videoEditing: { autoJoin: true, tailMs: 0, gapFill: 'black' } }, ms: 7500 }, { spec: videoSpec(), ms: 8500 }],
  }, [
    ...videoTimes.map(ms => video.videoFrameAt(videoSpec(), ms)),
    video.videoFrameAt({ ...videoSpec(), videoEditing: { autoJoin: true, tailMs: 0, gapFill: 'black' } }, 7500),
    video.videoFrameAt(videoSpec(), 8500),
  ])
  add('video_issues', {
    cases: [
      { spec: videoSpec(), assets },
      { spec: videoSpec(), assets: [] },
      { spec: { ...videoSpec(), videoClips: [{ id: U.clip1, assetId: U.assetA, atMs: 0, inMs: 0, durationMs: -5 }] }, assets },
      { spec: { ...videoSpec(), videoClips: [{ id: U.clip1, assetId: U.assetA, atMs: 0, inMs: 0, durationMs: 9000 }] }, assets },
    ],
  }, [
    video.videoIssues(videoSpec(), assets),
    video.videoIssues(videoSpec(), []),
    video.videoIssues({ ...videoSpec(), videoClips: [{ id: U.clip1, assetId: U.assetA, atMs: 0, inMs: 0, durationMs: -5 }] }, assets),
    video.videoIssues({ ...videoSpec(), videoClips: [{ id: U.clip1, assetId: U.assetA, atMs: 0, inMs: 0, durationMs: 9000 }] }, assets),
  ])

  // 视频编辑事务
  const linkCases = [
    { spec: videoSpec(), actionId: U.action1, clipId: U.clip2, assets, desktop: LAYOUTS.single },
    { spec: videoSpec(), actionId: U.action2, clipId: null, assets, desktop: LAYOUTS.single },
    { spec: videoSpec(), actionId: U.action3, clipId: U.clip1, assets, desktop: LAYOUTS.single },
    { spec: videoSpec(), actionId: '99999999-9999-4999-8999-999999999999', clipId: U.clip1, assets, desktop: LAYOUTS.single },
    { spec: { ...videoSpec(), tracks: [{ id: U.track1, group: 'icons', name: '图标 I1', locked: true }] }, actionId: U.action2, clipId: U.clip1, assets, desktop: LAYOUTS.single },
  ]
  add('link_action', { cases: linkCases }, linkCases.map(item => capture(() => videoEditing.linkAction(item.spec, item.actionId, item.clipId ?? undefined))))
  add('link_new_action', {
    cases: [
      { spec: { ...videoSpec(), actions: [{ id: U.action1, kind: 'hide-icons', atMs: 1500 }], actionLinks: [] }, actionId: U.action1 },
      { spec: { ...videoSpec(), actions: [{ id: U.action1, kind: 'show-desktop', atMs: 1500 }], actionLinks: [] }, actionId: U.action1 },
      { spec: { ...videoSpec(), actions: [{ id: U.action1, kind: 'hide-icons', atMs: 7000 }], actionLinks: [] }, actionId: U.action1 },
    ],
  }, [
    capture(() => videoEditing.linkNewAction({ ...videoSpec(), actions: [{ id: U.action1, kind: 'hide-icons', atMs: 1500 }], actionLinks: [] }, U.action1)),
    capture(() => videoEditing.linkNewAction({ ...videoSpec(), actions: [{ id: U.action1, kind: 'show-desktop', atMs: 1500 }], actionLinks: [] }, U.action1)),
    capture(() => videoEditing.linkNewAction({ ...videoSpec(), actions: [{ id: U.action1, kind: 'hide-icons', atMs: 7000 }], actionLinks: [] }, U.action1)),
  ])
  const commitCases = [
    { before: videoSpec(), next: { ...videoSpec(), videoEditing: { autoJoin: true, tailMs: 1000, gapFill: 'hold' } }, assets, desktop: LAYOUTS.single },
    // 裁剪第一段到 1.5 秒并清空关联：走成功路径（时长按内容结束重算）。
    { before: videoSpec(), next: { ...videoSpec(), videoClips: [{ ...videoSpec().videoClips[0], durationMs: 1500 }, videoSpec().videoClips[1], videoSpec().videoClips[2]], actionLinks: [] }, assets, desktop: LAYOUTS.single },
    { before: videoSpec(), next: { ...videoSpec(), actions: [{ id: U.action1, kind: 'show-desktop', atMs: 0 }] }, assets, desktop: LAYOUTS.single },
  ]
  add('commit_video_edit', { cases: commitCases }, commitCases.map(item => capture(() => videoEditing.commitVideoEdit(item.before, item.next, item.assets, item.desktop))))
  const deleteCases = [
    { spec: videoSpec(), id: U.clip1, leaveGap: false, assets, desktop: LAYOUTS.single },
    { spec: videoSpec(), id: U.clip2, leaveGap: false, assets, desktop: LAYOUTS.single },
    { spec: videoSpec(), id: U.clip1, leaveGap: true, assets, desktop: LAYOUTS.single },
    { spec: baseSpec({ assetId: U.assetA }), id: U.spec, leaveGap: false, assets, desktop: LAYOUTS.single },
  ]
  add('delete_video_clip', { cases: deleteCases }, deleteCases.map(item => capture(() => videoEditing.deleteVideoClip(item.spec, item.id, item.leaveGap, item.assets, item.desktop))))
  add('reorder_video_clip', {
    cases: [
      { spec: videoSpec(), id: U.clip1, index: 1, assets, desktop: LAYOUTS.single },
      { spec: videoSpec(), id: U.clip3, index: 0, assets, desktop: LAYOUTS.single },
      { spec: videoSpec(), id: '99999999-9999-4999-8999-999999999999', index: 0, assets, desktop: LAYOUTS.single },
    ],
  }, [
    capture(() => videoEditing.reorderVideoClip(videoSpec(), U.clip1, 1, assets, LAYOUTS.single)),
    capture(() => videoEditing.reorderVideoClip(videoSpec(), U.clip3, 0, assets, LAYOUTS.single)),
    capture(() => videoEditing.reorderVideoClip(videoSpec(), '99999999-9999-4999-8999-999999999999', 0, assets, LAYOUTS.single)),
  ])
  add('change_video_clip', {
    cases: [
      { spec: videoSpec(), id: U.clip1, patch: { durationMs: 1500 }, assets, desktop: LAYOUTS.single },
      { spec: videoSpec(), id: U.clip1, patch: { atMs: 3000 }, assets, desktop: LAYOUTS.single },
      { spec: videoSpec(), id: U.clip2, patch: { inMs: 1000, durationMs: 1000 }, assets, desktop: LAYOUTS.single },
      { spec: videoSpec(), id: U.clip1, patch: { durationMs: 500 }, assets, desktop: LAYOUTS.single },
    ],
  }, [
    capture(() => videoEditing.changeVideoClip(videoSpec(), U.clip1, { durationMs: 1500 }, assets, LAYOUTS.single)),
    capture(() => videoEditing.changeVideoClip(videoSpec(), U.clip1, { atMs: 3000 }, assets, LAYOUTS.single)),
    capture(() => videoEditing.changeVideoClip(videoSpec(), U.clip2, { inMs: 1000, durationMs: 1000 }, assets, LAYOUTS.single)),
    capture(() => videoEditing.changeVideoClip(videoSpec(), U.clip1, { durationMs: 500 }, assets, LAYOUTS.single)),
  ])
  add('insert_video_clip', {
    cases: [
      { spec: videoSpec(), asset: assets[1], atMs: 6000, assets, desktop: LAYOUTS.single },
      { spec: videoSpec(), asset: assets[1], atMs: 2500, assets, desktop: LAYOUTS.single },
      { spec: videoSpec(), asset: assets[0], atMs: undefined, assets, desktop: LAYOUTS.single },
      { spec: { ...videoSpec(), videoEditing: { autoJoin: false, tailMs: 0, gapFill: 'hold' } }, asset: assets[1], atMs: 6500, assets, desktop: LAYOUTS.single },
      { spec: { ...videoSpec(), videoEditing: { autoJoin: false, tailMs: 0, gapFill: 'hold' } }, asset: assets[1], atMs: 6500, assets: undefined, desktop: LAYOUTS.single },
    ],
  }, [
    capture(() => videoEditing.insertVideoClip(videoSpec(), assets[1], 6000, assets, LAYOUTS.single)),
    capture(() => videoEditing.insertVideoClip(videoSpec(), assets[1], 2500, assets, LAYOUTS.single)),
    capture(() => videoEditing.insertVideoClip(videoSpec(), assets[0], undefined, assets, LAYOUTS.single)),
    capture(() => videoEditing.insertVideoClip({ ...videoSpec(), videoEditing: { autoJoin: false, tailMs: 0, gapFill: 'hold' } }, assets[1], 6500, assets, LAYOUTS.single)),
    capture(() => videoEditing.insertVideoClip({ ...videoSpec(), videoEditing: { autoJoin: false, tailMs: 0, gapFill: 'hold' } }, assets[1], 6500, undefined, LAYOUTS.single)),
  ])
  add('split_video_clip', {
    cases: [
      { spec: videoSpec(), id: U.clip1, atMs: 1000, assets, desktop: LAYOUTS.single },
      { spec: videoSpec(), id: U.clip1, atMs: 20, assets, desktop: LAYOUTS.single },
      { spec: baseSpec({ assetId: U.assetA }), id: U.spec, atMs: 1000, assets, desktop: LAYOUTS.single },
    ],
  }, [
    capture(() => videoEditing.splitVideoClip(videoSpec(), U.clip1, 1000, assets, LAYOUTS.single)),
    capture(() => videoEditing.splitVideoClip(videoSpec(), U.clip1, 20, assets, LAYOUTS.single)),
    capture(() => videoEditing.splitVideoClip(baseSpec({ assetId: U.assetA }), U.spec, 1000, assets, LAYOUTS.single)),
  ])
  add('replace_video_clip', {
    cases: [
      { spec: videoSpec(), id: U.clip1, asset: assets[1], assets, desktop: LAYOUTS.single },
      { spec: videoSpec(), id: U.clip1, asset: { ...assets[1], durationMs: 1000 }, assets, desktop: LAYOUTS.single },
      { spec: videoSpec(), id: U.clip2, asset: assets[0], assets, desktop: LAYOUTS.single },
    ],
  }, [
    capture(() => videoEditing.replaceVideoClip(videoSpec(), U.clip1, assets[1], assets, LAYOUTS.single)),
    capture(() => videoEditing.replaceVideoClip(videoSpec(), U.clip1, { ...assets[1], durationMs: 1000 }, assets, LAYOUTS.single)),
    capture(() => videoEditing.replaceVideoClip(videoSpec(), U.clip2, assets[0], assets, LAYOUTS.single)),
  ])
  add('add_video', {
    cases: [
      { spec: baseSpec({ assetId: U.assetA }), asset: assets[1], atMs: 6000 },
      { spec: baseSpec({ videoClips: [], assetId: null }), asset: assets[0], atMs: 0 },
      { spec: videoSpec(), asset: assets[1], atMs: 1000 },
      { spec: videoSpec(), asset: assets[1], atMs: 7000 },
      { spec: videoSpec(), asset: assets[1], atMs: undefined },
    ],
  }, [
    capture(() => video.addVideo(baseSpec({ assetId: U.assetA }), assets[1], 6000)),
    capture(() => video.addVideo(baseSpec({ videoClips: [], assetId: null }), assets[0], 0)),
    capture(() => video.addVideo(videoSpec(), assets[1], 1000)),
    capture(() => video.addVideo(videoSpec(), assets[1], 7000)),
    capture(() => video.addVideo(videoSpec(), assets[1], undefined)),
  ])

  // 编辑器事务（editor.tsx 的纯逻辑组合）
  const updateCases = [
    { spec: videoSpec(), patch: { actions: [...videoSpec().actions, { id: U.action4, kind: 'hide-icons', atMs: 2500 }] }, desktop: LAYOUTS.single },
    { spec: videoSpec(), patch: { actions: [{ id: U.action2, kind: 'hide-icons', atMs: 3500 }] }, desktop: LAYOUTS.single },
    { spec: videoSpec(), patch: { actions: [{ id: U.action2, kind: 'hide-icons', atMs: 5000 }] }, desktop: LAYOUTS.single },
    { spec: videoSpec(), patch: { videoEditing: { autoJoin: true, tailMs: 500, gapFill: 'hold' } }, desktop: LAYOUTS.single },
  ]
  add('update_spec', { cases: updateCases }, updateCases.map(item => capture(() => updateSpecRef(item.spec, item.patch, item.desktop))))
  const actionUpdateCases = [
    { spec: videoSpec(), id: U.action1, patch: { atMs: 1000 }, desktop: LAYOUTS.single },
    { spec: { ...videoSpec(), actions: [mouseAction(U.action1, 500, 1000)] }, id: U.action1, patch: { durationMs: 2000 }, desktop: LAYOUTS.single },
    { spec: { ...videoSpec(), actions: [{ id: U.action1, kind: 'hide-icons', atMs: 0, trackId: U.track1 }], tracks: [{ id: U.track1, group: 'icons', name: '锁定', locked: true }] }, id: U.action1, patch: { atMs: 500 }, desktop: LAYOUTS.single },
    { spec: { ...videoSpec(), actions: [mouseAction(U.action1, 0, 1000)] }, id: U.action1, patch: { durationMs: 3000 }, desktop: LAYOUTS.single },
  ]
  add('action_update', { cases: actionUpdateCases }, actionUpdateCases.map(item => capture(() => actionUpdateRef(item.spec, item.id, item.patch, item.desktop))))
  add('delete_action', {
    cases: [
      { spec: videoSpec(), id: U.action2, desktop: LAYOUTS.single },
      { spec: videoSpec(), id: '99999999-9999-4999-8999-999999999999', desktop: LAYOUTS.single },
    ],
  }, [
    capture(() => deleteActionRef(videoSpec(), U.action2, LAYOUTS.single)),
    capture(() => deleteActionRef(videoSpec(), '99999999-9999-4999-8999-999999999999', LAYOUTS.single)),
  ])
  const duplicateSpec = {
    ...videoSpec(),
    actions: [mouseAction(U.action1, 500, 1000), mouseAction(U.action2, 2000, 1000), { id: U.action3, kind: 'hide-icons', atMs: 0 }],
    actionLinks: [],
    tracks: [{ id: U.track1, group: 'mouse', name: '鼠标操作 M1', locked: false }],
  }
  add('duplicate_action', {
    cases: [
      { spec: duplicateSpec, id: U.action1, desktop: LAYOUTS.single },
      { spec: duplicateSpec, id: U.action3, desktop: LAYOUTS.single },
      { spec: { ...duplicateSpec, actions: [], tracks: [] }, id: U.action1, desktop: LAYOUTS.single },
      { spec: { ...duplicateSpec, tracks: [{ id: U.track1, group: 'mouse', name: '锁定', locked: true }] }, id: U.action1, desktop: LAYOUTS.single },
      { spec: { ...duplicateSpec, actions: [mouseAction(U.action1, 7000, 1000)] }, id: U.action1, desktop: LAYOUTS.single },
    ],
  }, [
    capture(() => duplicateActionRef(duplicateSpec, U.action1, LAYOUTS.single)),
    capture(() => duplicateActionRef(duplicateSpec, U.action3, LAYOUTS.single)),
    capture(() => duplicateActionRef({ ...duplicateSpec, actions: [], tracks: [] }, U.action1, LAYOUTS.single)),
    capture(() => duplicateActionRef({ ...duplicateSpec, tracks: [{ id: U.track1, group: 'mouse', name: '锁定', locked: true }] }, U.action1, LAYOUTS.single)),
    capture(() => duplicateActionRef({ ...duplicateSpec, actions: [mouseAction(U.action1, 7000, 1000)] }, U.action1, LAYOUTS.single)),
  ])
  const addCases = [
    { spec: videoSpec(), kind: 'icons-fall', at: 6000, preset: 'explode', track: null, stage: 'primary', desktop: LAYOUTS.single },
    { spec: videoSpec(), kind: 'icons-fall', at: 1000, preset: null, track: null, stage: 'all', desktop: LAYOUTS.dualNegative },
    { spec: videoSpec(), kind: 'mouse-sequence', at: 5000, preset: 'drag', track: null, stage: 'primary', desktop: LAYOUTS.single },
    { spec: videoSpec(), kind: 'force-field', at: 6000, preset: 'repel', track: null, stage: 'primary', desktop: LAYOUTS.single },
    { spec: videoSpec(), kind: 'window-open', at: 6000, preset: null, track: null, stage: 'primary', desktop: LAYOUTS.single },
    { spec: videoSpec(), kind: 'icons-fall', at: 7900, preset: null, track: null, stage: 'primary', desktop: LAYOUTS.single },
    { spec: videoSpec(), kind: 'icons-fall', at: 6000, preset: null, track: U.track1, stage: 'primary', desktop: LAYOUTS.single },
    { spec: videoSpec(), kind: 'show-icons', at: 7999, preset: null, track: null, stage: 'primary', desktop: LAYOUTS.single },
  ]
  add('add_action', { cases: addCases }, addCases.map(item => capture(() => addActionRef(item.spec, item.kind, item.at, item.preset, item.track, item.stage, item.desktop))))
  const fallSpec = { ...videoSpec(), actions: [fall(U.action1, 1000)], actionLinks: [] }
  const motionPresets = ['legacy', 'drop', 'explode', 'shockwave', 'wind', 'float']
  add('apply_motion_preset', { cases: motionPresets.map(preset => ({ spec: fallSpec, id: U.action1, preset, desktop: LAYOUTS.single })) }, motionPresets.map(preset => capture(() => applyMotionPresetRef(fallSpec, U.action1, preset, LAYOUTS.single))))
  add('update_motion', {
    cases: [
      { spec: fallSpec, id: U.action1, patch: { gravity: 2.5, speed: 0.4 }, desktop: LAYOUTS.single },
      { spec: videoSpec(), id: U.action1, patch: { gravity: 2.5 }, desktop: LAYOUTS.single },
    ],
  }, [
    capture(() => updateMotionRef(fallSpec, U.action1, { gravity: 2.5, speed: 0.4 }, LAYOUTS.single)),
    capture(() => updateMotionRef(videoSpec(), U.action1, { gravity: 2.5 }, LAYOUTS.single)),
  ])

  return {
    version: 1,
    generator: 'apps/desktop-egui/tools/p5a-event-package.mjs',
    note: '新生成的 UUID 归一化为 <new>；对象键已排序；undefined → null。',
    fixtures: { layouts: LAYOUTS, uuids: U, assets },
    cases,
  }
}

// editor.tsx 的纯逻辑组合（与 Rust `logic::editing::action` 的编辑事务对应）。
function updateSpecRef(spec, patch, desktop) {
  let next = { ...spec, ...patch }
  if (patch.actions) {
    next.actionLinks = next.actionLinks?.filter(l => next.actions.some(a => a.id === l.actionId)).map(l => {
      const action = next.actions.find(a => a.id === l.actionId)
      const old = spec.actions.find(a => a.id === l.actionId)
      const clip = video.videoClips(next).find(c => c.id === l.clipId)
      if (old && old.atMs !== action.atMs && clip) {
        if (action.atMs < clip.atMs || action.atMs >= clip.atMs + clip.durationMs) throw Error('动作移出了关联视频，请先将时间关联改为整场时间')
        return { ...l, sourceMs: clip.inMs + action.atMs - clip.atMs }
      }
      return l
    })
    if (next.videoEditing) next = videoEditing.fitContent(next, desktop)
  }
  return next
}

function actionUpdateRef(spec, id, patch, desktop) {
  const original = spec.actions.find(action => action.id === id)
  if (!original) return spec
  if (spec.tracks?.some(track => track.id === original.trackId && track.locked)) return spec
  if (original.kind === 'mouse-sequence' && typeof patch.durationMs === 'number') patch = { ...patch, ...mouse.retimeMouse(original, patch.durationMs) }
  const actions = spec.actions.map(action => action.id === id ? { ...action, ...patch } : action)
  const errors = mouseContract.mouseSequenceIssues(actions, spec.durationMs)
  if (errors.length) throw Error(errors[0])
  return updateSpecRef(spec, { actions }, desktop)
}

function deleteActionRef(spec, id, desktop) {
  return updateSpecRef(spec, { actions: spec.actions.filter(action => action.id !== id) }, desktop)
}

function duplicateActionRef(spec, id, desktop) {
  const selected = spec.actions.find(action => action.id === id)
  if (!selected || spec.actions.length >= 64) return spec
  if (spec.tracks?.some(track => track.id === selected.trackId && track.locked)) return spec
  const clone = { ...structuredClone(selected), id: randomUUID() }
  if (clone.kind === 'mouse-sequence') {
    clone.atMs += clone.durationMs
    for (const action of animation.sortedActions(spec.actions).filter(item => item.kind === 'mouse-sequence')) {
      if (action.atMs + action.durationMs > clone.atMs && action.atMs < clone.atMs + clone.durationMs) clone.atMs = action.atMs + action.durationMs
    }
    if (mouseContract.mouseSequenceIssues([...spec.actions, clone], spec.durationMs).length) throw Error('后方没有足够空闲时间复制这段鼠标操作。')
  }
  return videoEditing.linkNewAction(timeline.placeAction(spec, clone, desktop), clone.id)
}

function addActionRef(spec, kind, at, preset, track, stage, desktop) {
  if (spec.actions.length >= 64) return { spec, shortened: false }
  let action = editing.fitNewAction(kind, at, spec.durationMs, desktop)
  if (kind === 'mouse-sequence') {
    if (!desktop) throw Error('请先刷新桌面，再放置鼠标动作。')
    const tool = mouseEditing.mouseTools.find(item => item.id === preset) || mouseEditing.mouseTools[0]
    const nextClip = spec.actions.filter(item => item.kind === 'mouse-sequence' && item.atMs > at).sort((a, b) => a.atMs - b.atMs)[0]
    action = mouseEditing.createMouseTool(tool.id, Math.round(at), Math.min(spec.durationMs, nextClip?.atMs ?? spec.durationMs) - Math.round(at), desktop)
    const errors = mouseContract.mouseSequenceIssues([...spec.actions, action], spec.durationMs)
    if (errors.length) throw Error(errors[0])
  }
  if ((kind === 'icons-fall' || kind === 'force-field') && desktop) {
    const r = regionEditing.initialRegion(desktop, stage === 'primary' ? desktop.primary : desktop.bounds)
    if (stage === 'primary') {
      const p = regionEditing.viewRegion(desktop.bounds, desktop.primary)
      action.coordinateSpace = 'primary'
      action.region = { x: (r.x - p.x) / p.width, y: (r.y - p.y) / p.height, width: r.width / p.width, height: r.height / p.height }
    } else {
      action.coordinateSpace = 'desktop'
      action.region = r
    }
  }
  if (kind === 'force-field' && ['directional', 'attract', 'repel'].includes(preset || '')) action.forceType = preset
  if (kind === 'icons-fall' && preset && [...Object.keys(animation.motionPresets), 'custom'].includes(preset)) {
    action.motion = structuredClone(animation.motionPresets[preset === 'custom' ? 'drop' : preset].motion)
    if (preset === 'custom') action.motion.preset = 'custom'
    action.style = preset === 'explode' ? 'tumble' : preset === 'float' ? 'float' : 'gravity'
    if (preset === 'explode') { action.order = 'center-out'; action.staggerMs = 0 }
  }
  const shortened = 'durationMs' in action && action.durationMs < (kind === 'window-move' ? 1000 : 900)
  return {
    spec: videoEditing.linkNewAction(timeline.placeAction(spec, action, desktop, track ?? undefined, track === '__new__'), action.id),
    shortened,
  }
}

function applyMotionPresetRef(spec, id, preset, desktop) {
  const fall = spec.actions.find(action => action.id === id)
  if (!fall) return spec
  const style = preset === 'explode' ? 'tumble' : preset === 'shockwave' ? 'bounce' : preset === 'wind' || preset === 'float' ? 'float' : preset === 'legacy' ? fall.style : 'gravity'
  const staggerMs = preset === 'explode' ? 0 : preset === 'shockwave' ? 25 : preset === 'wind' || preset === 'float' ? 40 : fall.staggerMs
  const order = preset === 'explode' || preset === 'shockwave' || preset === 'float' ? 'center-out' : fall.order
  return actionUpdateRef(spec, id, { motion: structuredClone(animation.motionPresets[preset].motion), style, staggerMs, order }, desktop)
}

function updateMotionRef(spec, id, patch, desktop) {
  const fall = spec.actions.find(action => action.id === id)
  if (!fall) return spec
  return actionUpdateRef(spec, id, { motion: { ...fall.motion, ...patch, preset: 'custom' } }, desktop)
}

// ---------------------------------------------------------------------------
// 入口
// ---------------------------------------------------------------------------

const [command, ...rest] = process.argv.slice(2)
if (command === 'fixtures') {
  const outDir = option(rest, 'out-dir', join(here, '..', 'tests', 'fixtures', 'p5a'))
  await makeFixtures(resolve(outDir))
  const golden = makeGolden()
  writeFileSync(join(resolve(outDir), 'editing-golden.json'), JSON.stringify(golden, null, 2))
  console.log(`golden: ${golden.cases.length} 组，写入 ${join(resolve(outDir), 'editing-golden.json')}`)
} else if (command === 'validate') {
  const target = rest[0]
  if (!target) {
    console.error('用法: node ... tools/p5a-event-package.mjs validate <package.zip> [--out evidence.json] [--store-dir dir]')
    process.exit(2)
  }
  await validate(resolve(target), option(rest, 'out') ? resolve(option(rest, 'out')) : undefined, option(rest, 'store-dir') ? resolve(option(rest, 'store-dir')) : undefined)
} else {
  console.error('用法: fixtures --out-dir <dir> | validate <package.zip>')
  process.exit(2)
}
