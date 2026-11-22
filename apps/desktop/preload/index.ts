import { contextBridge, ipcRenderer, webUtils } from 'electron'
import type { AppEvent, DesktopApi } from '../../../packages/contracts/index.ts'
const api: DesktopApi = {
  filePath: file => webUtils.getPathForFile(file),
  companion:command=>ipcRenderer.invoke('too:companion',command),
  tuling:command=>ipcRenderer.invoke('too:tuling',command),
  windowChrome: palette => ipcRenderer.send('too:window-chrome', palette),
  interactionUi: action => ipcRenderer.invoke('too:interaction-ui',action),
  request: command => ipcRenderer.invoke('too:request', command),
  subscribe: handler => { const listener = (_: Electron.IpcRendererEvent, event: AppEvent) => handler(event); ipcRenderer.on('too:event', listener); return () => ipcRenderer.removeListener('too:event', listener) },
  surface: () => ipcRenderer.invoke('too:surface'),
  media: message => ipcRenderer.send('too:media', message),
  onPlay: handler => { ipcRenderer.on('too:play', handler); return () => ipcRenderer.removeListener('too:play', handler) }
}
contextBridge.exposeInMainWorld('too', api)
