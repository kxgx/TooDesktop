import { createHash } from 'node:crypto'
import { mkdirSync, existsSync, readFileSync, copyFileSync, writeFileSync, renameSync } from 'node:fs'
import { join, resolve } from 'node:path'
import config from '../config/agent-runtime.json' with { type: 'json' }
import { windowsTarget, peArchitecture } from './windows-target.mjs'
const target = windowsTarget(), runtime = target.arch === 'arm64' ? config.nodeArm64 : config
const root = resolve(import.meta.dirname, '..'), destination = join(root, target.nodeDirectory)
mkdirSync(destination, { recursive: true })
const executable = join(destination, 'node.exe'), digest = path => createHash('sha256').update(readFileSync(path)).digest('hex')
if (!existsSync(executable) || digest(executable) !== runtime.nodeSha256) {
  if (digest(process.execPath) === runtime.nodeSha256) copyFileSync(process.execPath, executable)
  else {
    const response = await fetch(runtime.nodeUrl, { redirect: 'error', signal: AbortSignal.timeout(300000) })
    if (!response.ok) throw new Error(`Node 下载失败 ${response.status}`)
    const bytes = Buffer.from(await response.arrayBuffer())
    if (createHash('sha256').update(bytes).digest('hex') !== runtime.nodeSha256 || peArchitecture(bytes) !== target.arch) throw new Error('Node SHA-256 或架构不匹配')
    writeFileSync(`${executable}.partial`, bytes); renameSync(`${executable}.partial`, executable)
  }
}
const license = join(destination, 'LICENSE.txt')
if (!existsSync(license)) {
  const response = await fetch(config.licenseUrl, { signal: AbortSignal.timeout(60000) })
  if (!response.ok) throw new Error(`Node 许可下载失败 ${response.status}`)
  writeFileSync(license, await response.text())
}
if (peArchitecture(readFileSync(executable)) !== target.arch) throw Error('Node 架构不匹配')
writeFileSync(join(destination, '.verified-sha256'), runtime.nodeSha256 + '\n')
console.log(`助手 Node ${config.nodeVersion} ${target.arch} 已准备并校验`)
