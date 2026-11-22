import type { Asset, Snapshot } from '../contracts/index.ts'
import type { AssistantAsset, AssistantPayload, AssistantResult } from '../contracts/assistant.ts'

export function assetReference(asset: Asset): AssistantAsset {
  const { id, name, kind, width, height, durationMs, thumbnail } = asset
  return { id, name, kind, width, height, durationMs, thumbnail }
}
export function desktopPayload(snapshot: Snapshot): Extract<AssistantPayload, { kind: 'desktop' }> {
  const { settings } = snapshot
  const singleDisplay = snapshot.displays.find(display => display.id === settings.wallpaperDisplayId) || snapshot.displays.find(display => display.primary) || snapshot.displays[0]
  return { kind: 'desktop', layout: settings.wallpaperLayout, fit: settings.wallpaperFit, paused: settings.paused, status: snapshot.wallpaperStatus, displays: snapshot.displays.map(display => {
    const assetId = settings.wallpaperLayout === 'per-display' ? settings.wallpaperAssignments.find(item => item.displayId === display.id)?.assetId : settings.wallpaperLayout === 'single' && display.id !== singleDisplay?.id ? undefined : settings.wallpaperId
    const asset = snapshot.assets.find(item => item.id === assetId)
    return { ...display, ...(asset ? { wallpaper: assetReference(asset) } : {}) }
  }) }
}
export function toolResult(payload: AssistantPayload, text: string, extra: Pick<AssistantResult, 'assetId' | 'displayId'> = {}): AssistantResult {
  return { version: 1, capturedAt: new Date().toISOString(), payload, text, ...extra }
}
