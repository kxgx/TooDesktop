import { describe, expect, it, vi } from 'vitest'
import { WardrobeCache } from '../apps/desktop/renderer/src/wardrobe-cache.ts'
import { characterOutfits } from '../packages/core/character-catalog.ts'
import metadata from '../resources/characters/wardrobe-layout.json'

describe('wardrobe GPU ownership', () => {
  it('keeps only nearby assets through a complete catalog and disposes each once', async () => {
    const release = vi.fn(), load = vi.fn(async (id: string) => ({ id }))
    const cache = new WardrobeCache(load, release)
    for (let i = 0; i < 60; i++) {
      const ids = [i, (i + 1) % 60, (i + 59) % 60].map(String)
      cache.retain(ids); await Promise.all(ids.map(id => cache.ensure(id)))
      expect(cache.size).toBe(3)
      expect(cache.peek(String(i))?.id).toBe(String(i))
    }
    cache.dispose(); expect(cache.size).toBe(0)
    expect(release).toHaveBeenCalledTimes(load.mock.calls.length)
    expect(new Set(release.mock.calls.map(([value]) => value)).size).toBe(release.mock.calls.length)
    await expect(cache.ensure('59')).rejects.toHaveProperty('name', 'AbortError')
  })
  it('deduplicates loads and disposes late completion after eviction', async () => {
    let finish!: (value: { id: string }) => void
    const release = vi.fn(), load = vi.fn(() => new Promise<{ id: string }>(resolve => { finish = resolve }))
    const cache = new WardrobeCache(load, release); cache.retain(['a'])
    const pending = cache.ensure('a'); expect(cache.ensure('a')).toBe(pending)
    await Promise.resolve(); cache.retain(['b'])
    finish({ id: 'a' }); await expect(pending).rejects.toHaveProperty('name', 'AbortError')
    expect(cache.peek('a')).toBeUndefined(); expect(release).toHaveBeenCalledOnce()
  })
  it('cancels disposed loads and allows a failed asset to be retried', async () => {
    let signal!: AbortSignal
    const load = vi.fn(async (_id: string, s: AbortSignal) => { signal = s; throw Error('decode failed') })
    const cache = new WardrobeCache(load, vi.fn()); cache.retain(['a'])
    await expect(cache.ensure('a')).rejects.toThrow('decode failed'); expect(signal.aborted).toBe(true)
    await expect(cache.ensure('a')).rejects.toThrow('decode failed'); expect(load).toHaveBeenCalledTimes(2)
    const pending = cache.ensure('a'); cache.dispose()
    await expect(pending).rejects.toHaveProperty('name', 'AbortError'); expect(load).toHaveBeenCalledTimes(2)
  })
  it('has silhouette measurements and independent in-bounds prop crops for all approved art', () => {
    for (const outfit of characterOutfits) {
      const layout = metadata[outfit.portrait as keyof typeof metadata]
      expect(layout, outfit.portrait).toBeDefined()
      expect(layout.upperRight).toBeGreaterThan(.5); expect(layout.upperRight).toBeLessThanOrEqual(1)
      expect(layout.lowerLeft).toBeGreaterThanOrEqual(0); expect(layout.lowerLeft).toBeLessThan(.5)
      expect(layout.props).toHaveLength(2)
      for (const crop of layout.props) {
        expect(crop.x).toBeGreaterThanOrEqual(0); expect(crop.y).toBeGreaterThanOrEqual(0)
        expect(crop.x + crop.width).toBeLessThanOrEqual(1); expect(crop.y + crop.height).toBeLessThanOrEqual(1)
        expect(crop.aspect).toBeGreaterThan(0)
      }
      expect(layout.props[0].y + layout.props[0].height).toBeLessThanOrEqual(layout.props[1].y)
    }
  })
})
