import { createServer, type Server } from 'node:http'
import { readFile, realpath, lstat } from 'node:fs/promises'
import { resolve, relative, isAbsolute, join, extname } from 'node:path'
import { randomUUID } from 'node:crypto'

const mime: Record<string, string> = { '.html':'text/html', '.htm':'text/html', '.css':'text/css', '.js':'text/javascript', '.mjs':'text/javascript', '.json':'application/json', '.svg':'image/svg+xml', '.png':'image/png', '.jpg':'image/jpeg', '.jpeg':'image/jpeg', '.webp':'image/webp', '.gif':'image/gif', '.ico':'image/x-icon', '.woff':'font/woff', '.woff2':'font/woff2', '.wasm':'application/wasm', '.mp3':'audio/mpeg', '.wav':'audio/wav', '.mp4':'video/mp4', '.webm':'video/webm', '.txt':'text/plain' }
export async function previewFile(root: string, input: string) {
  if (isAbsolute(input) || input.includes(':') || input.includes('\0')) throw new Error('预览只能访问当前工作目录的相对文件')
  const base = await realpath(root), target = resolve(base, input), rel = relative(base, target)
  if (!rel || rel.startsWith('..') || isAbsolute(rel)) throw new Error('预览路径超出工作目录')
  let cursor = base
  for (const part of rel.split(/[\\/]/)) {
    if (part.startsWith('.')) throw new Error('预览不提供隐藏文件')
    cursor = join(cursor, part)
    if ((await lstat(cursor)).isSymbolicLink()) throw new Error('预览不访问目录链接')
  }
  const info = await lstat(target)
  if (!info.isFile() || info.size > 20 * 1024 * 1024 || !mime[extname(target).toLowerCase()]) throw new Error('预览文件类型或大小不受支持')
  return { path: target, type: mime[extname(target).toLowerCase()] }
}
export async function servePreview(root: string, path: string) {
  const canonical = await realpath(root), checked = await previewFile(canonical, path)
  if (!/\.html?$/i.test(checked.path)) throw new Error('请选择HTML入口文件；需要构建的项目请先启动开发服务器')
  const token = randomUUID(), server: Server = createServer((req, res) => { void (async () => {
    try {
      if (req.method !== 'GET' && req.method !== 'HEAD') { res.writeHead(405).end(); return }
      if (req.headers.host !== `127.0.0.1:${port}`) { res.writeHead(403).end(); return }
      const pathname = decodeURIComponent(new URL(req.url || '/', `http://127.0.0.1:${port}`).pathname)
      if (!pathname.startsWith(`/${token}/`)) { res.writeHead(404).end(); return }
      if (await realpath(root) !== canonical) throw new Error('目录已改变')
      const file = await previewFile(canonical, pathname.slice(token.length + 2))
      const bytes = await readFile(file.path)
      res.writeHead(200, { 'Content-Type': file.type + (file.type.startsWith('text/') ? '; charset=utf-8' : ''), 'X-Content-Type-Options': 'nosniff', 'Cache-Control': 'no-store', 'Referrer-Policy': 'no-referrer', 'Content-Security-Policy': "frame-ancestors 'none'" })
      res.end(req.method === 'HEAD' ? undefined : bytes)
    } catch { res.writeHead(404).end('Preview file unavailable') }
  })() })
  await new Promise<void>((yes, no) => { server.once('error', no); server.listen(0, '127.0.0.1', () => { server.removeListener('error', no); yes() }) })
  const port = (server.address() as { port: number }).port
  return { url: `http://127.0.0.1:${port}/${token}/${relative(canonical, checked.path).split(/[\\/]/).map(encodeURIComponent).join('/')}`, close: () => { server.closeAllConnections(); server.close() } }
}
