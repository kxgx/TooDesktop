import type { Socket } from 'node:net'

// docs/contracts/desktop-host-v1.md: one JSON message per line over a private named pipe.
export const desktopHostFlag = '--too-desktop-host'
const maxLine = 64 * 1024 * 1024

export type HostMessage = { t: string } & Record<string, unknown>

export function readMessages(socket: Socket, onMessage: (message: HostMessage) => void, onError: (error: Error) => void) {
  let buffer = ''
  socket.setEncoding('utf8')
  socket.on('data', (chunk: string) => {
    buffer += chunk
    if (buffer.length > maxLine) { buffer = ''; onError(new Error('桌面宿主消息过大')); socket.destroy(); return }
    for (let end = buffer.indexOf('\n'); end >= 0; end = buffer.indexOf('\n')) {
      const line = buffer.slice(0, end); buffer = buffer.slice(end + 1)
      if (!line) continue
      let message: unknown
      try { message = JSON.parse(line) } catch { onError(new Error('桌面宿主消息无法解析')); continue }
      if (message && typeof message === 'object' && typeof (message as HostMessage).t === 'string') onMessage(message as HostMessage)
    }
  })
}

export function writeMessage(socket: Socket, message: HostMessage) {
  if (!socket.destroyed && socket.writable) socket.write(JSON.stringify(message) + '\n')
}

export function errorText(error: unknown) { return error instanceof Error ? error.message : String(error) }
