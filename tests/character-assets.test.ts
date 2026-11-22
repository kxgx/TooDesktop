import { existsSync, readFileSync } from 'node:fs'
import { createHash } from 'node:crypto'
import { resolve } from 'node:path'
import { expect, it } from 'vitest'
import { characterOutfits, visibleCharacterOutfitIds } from '../packages/core/character-catalog.ts'
import replacements from '../resources/characters/user-art-20261008.json'
import original from '../resources/characters/original-4k-20261109-art.json'
import coverLayout from '../resources/characters/cover-layout.json'

// The outfit pictures are not part of the open-source repository; this check runs only where they are present.
it.skipIf(!existsSync(resolve('resources/characters/outfits/collection-v3/original4k-cover.png')))('ships the sixty existing outfits plus the exact latest user-supplied transparent default portraits', () => {
  expect(characterOutfits).toHaveLength(61)
  const assets = characterOutfits.flatMap(o => [o.cover, o.portrait, o.decor])
  expect(new Set(assets).size).toBe(183)
  expect(new Set(characterOutfits.map(o => o.id)).size).toBe(61)
  const hashes = new Set<string>()
  for (const file of assets) {
    const path = ['collection-v1', 'collection-v2', 'collection-v3'].map(collection => resolve('resources/characters/outfits', collection, file)).find(existsSync)
    expect(path, file + ' must be bundled').toBeDefined()
    const png = readFileSync(path!)
    hashes.add(createHash('sha256').update(png).digest('hex'))
    if(file.endsWith('-cover.png'))expect((coverLayout as Record<string,{sha256:string}>)[file].sha256,'Cover bounds must match the unchanged source image').toBe(createHash('sha256').update(png).digest('hex'))
    if(file==='original4k-decor.svg'){
      expect(png.toString()).toContain('viewBox="0 0 1024 1536"')
      expect(png.toString()).not.toMatch(/<script|<image|<filter|foreignObject/i)
      continue
    }
    expect(png.subarray(1, 4).toString()).toBe('PNG')
    expect(png[25], file + ' requires RGBA transparency').toBe(6)
    const replacement = [...replacements.assets, ...original.assets].find(asset => asset.file === file)
    // The extraction tool retains these user portraits at 937px wide / 1678px high.
    // Validate their recorded outputs rather than stretching them to fit old canvases.
    if (replacement) {
      expect(createHash('sha256').update(png).digest('hex')).toBe(replacement.sha256)
      expect([png.readUInt32BE(16), png.readUInt32BE(20)]).toEqual(replacement.dimensions)
      expect(png.readUInt32BE(16)).toBeGreaterThanOrEqual(file.startsWith('original4k-')?800:900)
    } else expect(png.readUInt32BE(16)).toBeGreaterThanOrEqual(1024)
    expect(png.readUInt32BE(20)).toBeGreaterThanOrEqual(1536)
  }
  expect(hashes.size).toBe(183)
  expect(original.assets.find(a=>a.role==='cover')?.sha256).not.toBe(original.assets.find(a=>a.role==='pose')?.sha256)
  for(const asset of original.assets)expect(createHash('sha256').update(readFileSync(resolve('resources/characters',asset.sourceFile))).digest('hex')).toBe(asset.sourceSha256)
  expect(createHash('sha256').update(readFileSync(resolve('resources/characters',original.sourceFile))).digest('hex')).toBe(original.sourceSha256)
  expect(characterOutfits.slice(0, 4).map(o => o.id)).toEqual(['original-4k-v1','shirt-v1', 'sport-v1', 'evening-v1'])
  expect(characterOutfits.filter(o => !visibleCharacterOutfitIds.includes(o.id)).every(o => o.eventIds.length === 0 && o.dailyNames.length === 0)).toBe(true)
  const catalog = JSON.parse(readFileSync('resources/builtin-events/catalog.json', 'utf8'))
  for (const outfit of characterOutfits.filter(o => visibleCharacterOutfitIds.includes(o.id))) {
    expect(outfit.eventIds.length, outfit.name).toBe(outfit.dailyNames.length)
    expect(outfit.eventIds.length, outfit.name).toBeGreaterThan(0)
    expect(outfit.eventIds.every(id => catalog.events.some((e: { id: string }) => e.id === id))).toBe(true)
  }
})
