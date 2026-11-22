import type { CharacterOutfit } from '../../../../packages/core/character-catalog.ts'

export type WardrobePalette = 'rose' | 'blue' | 'sage' | 'violet' | 'sand' | 'teal' | 'wine'
export type WardrobePattern = 'linen' | 'sport' | 'circuit' | 'contour' | 'silk' | 'moon' | 'check' | 'quilt' | 'clock' | 'wave' | 'petal' | 'score'
export type WardrobeStyle = { palette: WardrobePalette; pattern: WardrobePattern; variant: number }
// Presentation metadata only: no generated media, model calls or playback affiliations.
const groups: [WardrobePalette, WardrobePattern, string][] = [
  ['rose', 'circuit', 'original-4k'], ['rose', 'linen', 'shirt cafe baker chef'], ['blue', 'sport', 'sport ski badminton baseball cycling'],
  ['sand', 'linen', 'evening artist'], ['blue', 'check', 'academy librarian'],
  ['sage', 'contour', 'forest ranger equestrian'], ['violet', 'circuit', 'cyber synth'],
  ['blue', 'wave', 'sailor captain marine'], ['sage', 'silk', 'hanfu wuxia lotus'],
  ['sand', 'check', 'retro detective victorian'], ['blue', 'quilt', 'winter'],
  ['sage', 'petal', 'garden florist fairy'], ['violet', 'moon', 'starlight witch magician'],
  ['teal', 'wave', 'rain'], ['blue', 'linen', 'denim'], ['sand', 'contour', 'pilot safari photographer'],
  ['blue', 'moon', 'astronaut knight'], ['sand', 'clock', 'mechanic steampunk'],
  ['rose', 'petal', 'yukata sakura'], ['wine', 'petal', 'gothic'], ['violet', 'score', 'symphony'],
  ['teal', 'sport', 'tennis'], ['violet', 'sport', 'skater'], ['rose', 'quilt', 'pajama rabbit'],
  ['wine', 'silk', 'festival christmas'], ['rose', 'score', 'idol ballet'], ['sand', 'check', 'chess'],
  ['sage', 'petal', 'qipao'], ['sand', 'silk', 'dunhuang'], ['wine', 'circuit', 'racer'], ['rose', 'circuit', 'neko']
]
export const wardrobeStyles = Object.fromEntries(groups.flatMap(([palette, pattern, ids]) => ids.split(' ').map((id, variant) => [id + '-v1', { palette, pattern, variant }]))) as Record<string, WardrobeStyle>
export const wardrobeStyle = (outfit: CharacterOutfit): WardrobeStyle => wardrobeStyles[outfit.id] || { palette: 'rose', pattern: 'linen', variant: 0 }

/** Repaint a single reusable texture when the displayed outfit or theme changes. */
export function paintWardrobePattern(ctx: CanvasRenderingContext2D, style: WardrobeStyle, paper: string, ink: string) {
  const { width, height } = ctx.canvas
  ctx.save(); ctx.scale(width / 512, height / 850)
  ctx.fillStyle = paper; ctx.fillRect(0, 0, 512, 850)
  ctx.strokeStyle = ink; ctx.lineWidth = 2; ctx.globalAlpha = .42
  ctx.beginPath()
  const offset = style.variant * 9
  switch (style.pattern) {
    case 'linen':
      for (let y = 25 + offset; y < 850; y += 42) { ctx.moveTo(0, y); ctx.lineTo(512, y) }
      ctx.setLineDash([5, 7]); ctx.moveTo(34, 0); ctx.lineTo(34, 850); ctx.moveTo(478, 0); ctx.lineTo(478, 850); break
    case 'sport':
      for (let x = -600 + offset; x < 600; x += 82) { ctx.moveTo(x, 0); ctx.lineTo(x + 580, 850) }
      ctx.lineWidth = 9; break
    case 'circuit':
      for (let y = 38 + offset; y < 850; y += 115) { ctx.moveTo(0, y); ctx.lineTo(65, y); ctx.lineTo(92, y + 30); ctx.lineTo(92, y + 82); ctx.moveTo(512, y + 30); ctx.lineTo(449, y + 30); ctx.lineTo(422, y + 55); ctx.lineTo(422, y + 82) }
      ctx.lineWidth = 3; break
    case 'contour':
    case 'wave':
    case 'silk':
      for (let i = 0; i < 10; i++) { ctx.moveTo(-80, 40 + i * 100 + offset); ctx.bezierCurveTo(150, (style.pattern === 'silk' ? 230 : -60) + i * 85, 350, (style.pattern === 'silk' ? -130 : 170) + i * 85, 592, 90 + i * 80) }
      break
    case 'moon':
    case 'clock': {
      const cy = style.pattern === 'moon' ? 210 : 700
      for (let i = 0; i < 5; i++) { const r = 60 + i * 23; ctx.moveTo(425 + r, cy); ctx.arc(425, cy, r, 0, Math.PI * 2) }
      for (let i = 0; i < 17; i++) { const x = (i * 137 + 43 + offset) % 500, y = (i * 229 + 35) % 830; ctx.moveTo(x - 3, y); ctx.lineTo(x + 3, y); ctx.moveTo(x, y - 3); ctx.lineTo(x, y + 3) }
      break
    }
    case 'check':
      for (let x = 15 + offset; x < 512; x += 56) { ctx.moveTo(x, 0); ctx.lineTo(x, 850) }
      for (let y = 15 + offset; y < 850; y += 56) { ctx.moveTo(0, y); ctx.lineTo(512, y) } break
    case 'quilt':
      for (let x = -850 + offset; x < 1350; x += 100) { ctx.moveTo(x, 0); ctx.lineTo(x + 850, 850); ctx.moveTo(x, 0); ctx.lineTo(x - 850, 850) } break
    case 'petal':
      for (let y = 100 + offset; y < 850; y += 190) for (const x of [48, 460]) { ctx.moveTo(x, y - 45); ctx.bezierCurveTo(x + 45, y - 10, x + 25, y + 25, x, y + 40); ctx.bezierCurveTo(x - 25, y + 5, x - 20, y - 25, x, y - 45) } break
    case 'score':
      for (let y = 60 + offset; y < 850; y += 170) for (let i = 0; i < 5; i++) { ctx.moveTo(0, y + i * 11); ctx.lineTo(512, y + i * 11 + 80) } break
  }
  ctx.stroke(); ctx.restore()
}
