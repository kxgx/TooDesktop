// llama.cpp for the ARM64 package: the official b12318 Windows Vulkan ARM64 build (MIT), same version and backend as
// the x64 .runtime/llama. Downloaded once into .tools/setup, verified, and unpacked into .runtime/llama-arm64.
// TOO_LLAMA_ARM64_URL can point at a mirror of the same file (the hash is still checked).
import { createHash } from 'node:crypto'
import { spawnSync } from 'node:child_process'
import { createReadStream, existsSync, mkdirSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
const root = resolve(import.meta.dirname, '..')
const file = 'llama-b12318-bin-win-vulkan-arm64.zip'
const url = process.env.TOO_LLAMA_ARM64_URL || `https://github.com/ggml-org/llama.cpp/releases/download/b12318/${file}`
const expected = process.env.TOO_LLAMA_ARM64_SHA256 || '3c7da9021a3d21653bf546ca722d8ef22d2e20b618ad05b054c15a0e7f4fb2dd'
const archive = join(root, '.tools/setup', file), target = join(root, '.runtime/llama-arm64')
const sha = path => new Promise((ok, fail) => { const h = createHash('sha256'); createReadStream(path).on('data', d => h.update(d)).on('end', () => ok(h.digest('hex'))).on('error', fail) })

mkdirSync(join(root, '.tools/setup'), { recursive: true })
if (!existsSync(archive)) {
  console.log('下载', url)
  const response = await fetch(url)
  if (!response.ok) throw Error(`下载失败：${response.status} ${url}`)
  writeFileSync(archive + '.part', Buffer.from(await response.arrayBuffer())); renameSync(archive + '.part', archive)
}
const hash = await sha(archive)
if (expected && hash !== expected) { rmSync(archive); throw Error(`llama.cpp ARM64 包校验失败：${hash}`) }
console.log(`${file} sha256 ${hash}`)
if (!existsSync(join(target, 'llama-server.exe'))) {
  rmSync(target, { recursive: true, force: true }); mkdirSync(target, { recursive: true })
  const r = spawnSync('tar.exe', ['-xf', archive, '-C', target], { stdio: 'inherit' })
  if (r.status !== 0 || !existsSync(join(target, 'llama-server.exe'))) throw Error('llama.cpp ARM64 解压失败')
}
console.log('llama.cpp arm64 ->', target)
