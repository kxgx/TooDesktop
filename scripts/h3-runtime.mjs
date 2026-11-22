import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { H3RuntimeInstaller } from '../packages/generation/runtime-installer.ts'
import { ComfyUIGenerationBackend } from '../packages/integrations/comfyui-generation.ts'

const projectRoot = dirname(dirname(fileURLToPath(import.meta.url)))
const generationRoot = join(projectRoot, '.data', 'app', 'generation')
const catalog = JSON.parse(readFileSync(join(projectRoot, 'config', 'h3-runtime.json'), 'utf8'))
const extractor = join(projectRoot, 'native', 'desktop-runtime', 'target', 'x86_64-pc-windows-gnullvm', 'release', 'too-desktop-runtime.exe')
const installer = new H3RuntimeInstaller(generationRoot, catalog, fetch, extractor)
const operation = process.argv[2] || 'status'
const controller = new AbortController()
process.once('SIGINT', () => controller.abort(new Error('用户取消安装')))
process.once('SIGTERM', () => controller.abort(new Error('安装进程结束')))
const size = value => `${(value / 1_000_000_000).toFixed(2)} GB`

if (operation === 'status') {
  const status = await installer.status()
  console.log(`${status.name} ${status.version}: ${status.ready ? '已安装' : '未完成'} · ${size(status.installedBytes)} / ${size(status.totalBytes)}`)
} else if (operation === 'install') {
  console.log(`准备安装 ${installer.catalog.name}，需下载 ${size(installer.catalog.archive.bytes + installer.catalog.core.bytes)}。大型运行时优先从 ComfyUI 官方亚洲镜像直连。`)
  let lastLine = 0
  await installer.install(progress => {
    if (Date.now() - lastLine < 1000 && progress.stage.startsWith('downloading')) return
    lastLine = Date.now()
    const percent = (100 * progress.completedBytes / progress.totalBytes).toFixed(1)
    console.log(`${percent}% · ${progress.detail}${progress.source ? ` · ${new URL(progress.source).hostname}` : ''}`)
  }, controller.signal)
  const backend = new ComfyUIGenerationBackend(generationRoot, () => {}, join(projectRoot, 'resources', 'generation-packages'))
  await backend.activate(installer.catalog.packageId)
  await backend.close()
  console.log('运行时校验通过，MiniMax H3 原生工作流包已启用。')
} else {
  throw new Error('用法：pnpm h3:runtime:status | pnpm h3:runtime:install')
}
