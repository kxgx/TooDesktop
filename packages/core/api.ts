import { createServer, type Server } from 'node:http'
import { randomBytes, timingSafeEqual } from 'node:crypto'
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { z } from 'zod'
import { commandSchema } from '../contracts/index.ts'
import type { Application } from './application.ts'
export async function startApi(app: Application): Promise<Server> {
  const token = randomBytes(32).toString('hex'), seen = new Map<string, number>()
  const envelope = z.object({ v: z.literal(1), requestId: z.string().uuid(), command: commandSchema }).strict()
  const server = createServer(async (request, response) => {
    const send = (status: number, data: unknown) => { response.writeHead(status, { 'Content-Type': 'application/json; charset=utf-8', 'Cache-Control': 'no-store' }); response.end(JSON.stringify(data)) }
    const supplied = Buffer.from(request.headers.authorization?.replace(/^Bearer /, '') || '')
    if (request.headers.origin || supplied.length !== token.length || !timingSafeEqual(supplied, Buffer.from(token))) { send(401, { ok: false, code: 'unauthorized' }); return }
    if (request.method !== 'POST' || request.url !== '/v1/commands') { send(404, { ok: false, code: 'not_found' }); return }
    try {
      let body = ''
      for await (const chunk of request) { body += chunk.toString(); if (body.length > 65536) throw new Error('请求超过大小限制') }
      const message = envelope.parse(JSON.parse(body))
      if (message.command.type.startsWith('assistant.') || message.command.type.startsWith('event.package.') || message.command.type.startsWith('character.') || ['assets.import', 'app.open-data', 'app.copy-diagnostics', 'app.open-logs'].includes(message.command.type)) { send(403, { ok: false, code: 'gui_only' }); return }
      const now = Date.now(); for (const [id, time] of seen) if (now - time > 300000) seen.delete(id)
      if (seen.has(message.requestId)) { send(409, { ok: false, code: 'duplicate_request' }); return }
      if (seen.size > 10000) { send(429, { ok: false, code: 'rate_limited' }); return }
      seen.set(message.requestId, now)
      send(200, { v: 1, requestId: message.requestId, ...await app.request(message.command) })
    } catch (error) { send(400, { ok: false, code: 'invalid_request', error: error instanceof Error ? error.message : String(error) }) }
  })
  server.requestTimeout = 10000
  await new Promise<void>((resolve, reject) => { server.once('error', reject); server.listen(0, '127.0.0.1', resolve) })
  const address = server.address()
  if (address && typeof address === 'object') { app.apiPort = address.port; writeFileSync(join(app.store.root, 'local-api.json'), JSON.stringify({ endpoint: `http://127.0.0.1:${address.port}/v1/commands`, token, protocol: 1 }, null, 2)) }
  return server
}
