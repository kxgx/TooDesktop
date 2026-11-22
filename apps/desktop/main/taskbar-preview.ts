import { desktopCapturer, screen } from 'electron'
import type { DesktopLayout } from '../../../packages/contracts/index.ts'

// Only cropped system-bar pixels leave the main process; full screenshots are transient.
export async function captureTaskbars(layout: DesktopLayout): Promise<NonNullable<DesktopLayout['taskbars']>> {
  const displays = screen.getAllDisplays()
  const sources = await desktopCapturer.getSources({ types: ['screen'], thumbnailSize: { width: 2560, height: 2560 } })
  const result: NonNullable<DesktopLayout['taskbars']> = []
  for (const display of displays) {
    const physical = screen.dipToScreenRect(null, display.bounds)
    const native = layout.displays.find(item => item.bounds.x === physical.x && item.bounds.y === physical.y && Math.abs(item.bounds.width - physical.width) <= 2 && Math.abs(item.bounds.height - physical.height) <= 2)
    const source = sources.find(item => item.display_id === String(display.id))
    if (!native || !source || source.thumbnail.isEmpty()) continue
    const b = native.bounds, w = native.workArea
    const strips = [
      { x: b.x, y: b.y, width: b.width, height: w.y - b.y },
      { x: b.x, y: w.y + w.height, width: b.width, height: b.y + b.height - w.y - w.height },
      { x: b.x, y: w.y, width: w.x - b.x, height: w.height },
      { x: w.x + w.width, y: w.y, width: b.x + b.width - w.x - w.width, height: w.height }
    ].filter(rect => rect.width > 0 && rect.height > 0)
    const size = source.thumbnail.getSize()
    for (const bounds of strips) {
      const x = Math.max(0, Math.round((bounds.x - b.x) / b.width * size.width)), y = Math.max(0, Math.round((bounds.y - b.y) / b.height * size.height))
      const width = Math.min(size.width - x, Math.round(bounds.width / b.width * size.width)), height = Math.min(size.height - y, Math.round(bounds.height / b.height * size.height))
      if (width > 0 && height > 0) result.push({ bounds, image: source.thumbnail.crop({ x, y, width, height }).toDataURL() })
    }
  }
  return result
}
