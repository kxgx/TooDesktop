import type { BrowserWindow } from 'electron'
import { mkdir, rm, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import type { Asset, MediaEdit, SurfacePayload } from '../../../packages/contracts/index.ts'
import { Store, AppError, type MediaInfo } from '../../../packages/core/store.ts'
import { validateMediaEdit, type MediaEditPort } from '../../../packages/core/media-edit.ts'

export function createMediaEditor(store: Store, make: (options: Electron.BrowserWindowConstructorOptions, payload: SurfacePayload) => BrowserWindow, load: (win: BrowserWindow) => Promise<void>, handlers: Map<number, (message: any) => void>, probe: (store: Store, id: string, kind: Asset['kind']) => Promise<MediaInfo>): MediaEditPort {
  let active: { id: string; cancel(): void } | undefined
  let finished = Promise.resolve()
  return {
    cancel(id) { if (active?.id === id) active.cancel() },
    async close() { active?.cancel(); await finished },
    async derive(edit: MediaEdit) {
      if (active) throw new AppError('busy', '请先完成或取消当前媒体处理')
      const asset = store.asset(edit.assetId)
      validateMediaEdit(asset, edit)
      const win = make({ show: false, width: 640, height: 360, skipTaskbar: true }, { kind: 'media-edit', asset, edit })
      win.webContents.setAudioMuted(true)
      const folder = join(store.root, 'media-temp'), path = join(folder, `${edit.id}.${edit.operation === 'trim' ? 'webm' : 'png'}`)
      let cancelled = false
      const controller = new AbortController()
      let finishWork!: () => void
      finished = new Promise<void>(resolve => { finishWork = resolve })
      try {
        const bytes = await new Promise<Buffer>((resolve, reject) => {
          let settled = false
          const finish = (error?: Error, data?: Buffer) => { if (settled) return; settled = true; clearTimeout(timer); if (!win.isDestroyed()) win.destroy(); error ? reject(error) : resolve(data!) }
          const timer = setTimeout(() => finish(new Error('媒体处理超时，请缩短片段后重试')), 90000)
          active = { id: edit.id, cancel() { cancelled = true; controller.abort(); finish(new DOMException('媒体处理已取消', 'AbortError')) } }
          win.webContents.on('render-process-gone', () => finish(new Error('媒体处理进程异常退出')))
          handlers.set(win.webContents.id, message => {
            if (message.type === 'error') finish(new Error(String(message.error).slice(0, 2000)))
            else if (message.type === 'derived' && message.bytes instanceof Uint8Array && message.bytes.length > 0 && message.bytes.length <= 256 * 1024 * 1024) finish(undefined, Buffer.from(message.bytes))
          })
          void load(win).catch(error => finish(error))
        })
        await mkdir(folder, { recursive: true }); await writeFile(path, bytes)
        if (cancelled) return { cancelled: true }
        const label = { frame: '截帧', crop: '裁图', trim: '剪辑' }[edit.operation]
        return await store.importFile(path, (id, kind) => probe(store, id, kind), asset.source, { name: `${asset.name.replace(/\.[^.]+$/, '')} · ${label}.${edit.operation === 'trim' ? 'webm' : 'png'}`, derivation: { assetId: asset.id, operation: edit.operation, startMs: edit.startMs, ...(edit.endMs ? { endMs: edit.endMs } : {}), ...(edit.region ? { region: edit.region } : {}) } }, controller.signal)
      } catch (error) { if (cancelled) return { cancelled: true }; throw error }
      finally { if (!win.isDestroyed()) win.destroy(); try { await rm(path, { force: true }) } finally { active = undefined; finishWork() } }
    }
  }
}
