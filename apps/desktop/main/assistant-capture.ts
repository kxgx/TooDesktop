import type { BrowserWindow } from 'electron'

/** Chromium may discard a surface during a window resize; retry that transient capture only. */
export async function captureAssistantFrame(window: BrowserWindow) {
  for (let attempt = 0; ; attempt++) {
    try { return await window.webContents.capturePage() }
    catch (error) { if (attempt >= 2 || !String(error).includes('UnknownVizError')) throw error; await new Promise(resolve => setTimeout(resolve, 250)) }
  }
}
