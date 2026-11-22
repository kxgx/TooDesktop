// stable-diffusion.cpp for 本地生图 (R060): the official master-1106-532d2c1 Windows Vulkan x64 build (MIT; ggml MIT), the
// same GPU backend as the bundled llama.cpp. Downloaded once into .tools/setup, verified, and unpacked into .runtime/sdcpp
// (dev builds run it from there; electron-builder ships it as resources/sdcpp). x64 only: there is no Windows ARM64 build.
// TOO_SDCPP_URL can point at a mirror of the same file, TOO_SDCPP_ZIP at a copy already on disk (the hash is still checked).
import { createHash } from 'node:crypto'
import { spawnSync } from 'node:child_process'
import { copyFileSync, createReadStream, existsSync, mkdirSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
const root = resolve(import.meta.dirname, '..')
const file = 'sd-master-532d2c1-bin-win-vulkan-x64.zip'
const url = process.env.TOO_SDCPP_URL || `https://github.com/leejet/stable-diffusion.cpp/releases/download/master-1106-532d2c1/${file}`
const expected = '3e66222c87ca27074e1fd8ce79706eef17a8aaf39949906aa1bee7e060f22ecc'
const archive = join(root, '.tools/setup', file), target = join(root, '.runtime/sdcpp')
const sha = path => new Promise((ok, fail) => { const h = createHash('sha256'); createReadStream(path).on('data', d => h.update(d)).on('end', () => ok(h.digest('hex'))).on('error', fail) })

mkdirSync(join(root, '.tools/setup'), { recursive: true })
if (!existsSync(archive)) {
  if (process.env.TOO_SDCPP_ZIP) copyFileSync(process.env.TOO_SDCPP_ZIP, archive + '.part')
  else {
    console.log('下载', url)
    const response = await fetch(url)
    if (!response.ok) throw Error(`下载失败：${response.status} ${url}`)
    writeFileSync(archive + '.part', Buffer.from(await response.arrayBuffer()))
  }
  renameSync(archive + '.part', archive)
}
const hash = await sha(archive)
if (hash !== expected) { rmSync(archive); throw Error(`stable-diffusion.cpp 包校验失败：${hash}`) }
console.log(`${file} sha256 ${hash}`)
if (!existsSync(join(target, 'sd-cli.exe'))) {
  rmSync(target, { recursive: true, force: true }); mkdirSync(target, { recursive: true })
  const r = spawnSync('tar.exe', ['-xf', archive, '-C', target], { stdio: 'inherit' })
  if (r.status !== 0 || !existsSync(join(target, 'sd-cli.exe'))) throw Error('stable-diffusion.cpp 解压失败')
}
console.log('stable-diffusion.cpp ->', target)
