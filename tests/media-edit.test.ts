import { describe, expect, it } from 'vitest'
import { commandSchema, type Asset } from '../packages/contracts/index.ts'
import { validateMediaEdit } from '../packages/core/media-edit.ts'
describe('non destructive media edits', () => {
  const asset = { id: crypto.randomUUID(), kind: 'video', durationMs: 8000, width: 1280, height: 720 } as Asset
  const edit = { id: crypto.randomUUID(), assetId: asset.id, operation: 'trim' as const, startMs: 1500, endMs: 3500 }
  it('accepts bounded asset references and rejects paths, invalid time ranges and oversized decodes', () => {
    expect(commandSchema.parse({ type: 'assets.derive', edit })).toEqual({ type: 'assets.derive', edit })
    expect(() => commandSchema.parse({ type: 'assets.derive', edit: { ...edit, path: 'C:/private.mp4' } })).toThrow()
    expect(() => validateMediaEdit(asset, edit)).not.toThrow()
    expect(() => validateMediaEdit(asset, { ...edit, endMs: 9000 })).toThrow('原视频')
    expect(() => validateMediaEdit(asset, { ...edit, endMs: 1000 })).toThrow()
    expect(() => validateMediaEdit({ ...asset, width: 50000 }, edit)).toThrow('像素')
    expect(() => validateMediaEdit(asset, { ...edit, operation: 'crop', region: { x: 0, y: 0, width: 1, height: 1 } })).toThrow('图片')
  })
})
