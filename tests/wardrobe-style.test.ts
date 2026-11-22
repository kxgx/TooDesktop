import { describe, expect, it } from 'vitest'
import { characterOutfits } from '../packages/core/character-catalog.ts'
import { wardrobeStyles, wardrobeStyle } from '../apps/desktop/renderer/src/wardrobe-style.ts'

describe('outfit presentation catalog', () => {
  it('explicitly styles every real outfit without changing media affiliations', () => {
    expect(Object.keys(wardrobeStyles).sort()).toEqual(characterOutfits.map(o => o.id).sort())
    for (const outfit of characterOutfits) expect(wardrobeStyle(outfit)).toBe(wardrobeStyles[outfit.id])
    expect(new Set(characterOutfits.map(o => wardrobeStyle(o).pattern)).size).toBe(12)
  })
})
