import type { WallpaperDisplay } from '../contracts/index.ts'

// Presentation only. The playback owner decides when the real frame is ready.
export interface DesktopLoadingPort {
  begin(displays?: WallpaperDisplay[], signal?: AbortSignal): Promise<() => void>
}
