import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { H3ModelRepository } from '../packages/generation/model-repository.ts'

const projectRoot = dirname(dirname(fileURLToPath(import.meta.url)))
const catalog = JSON.parse(readFileSync(join(projectRoot, 'config', 'h3-models.json'), 'utf8'))
const repository = new H3ModelRepository(join(projectRoot, '.data', 'app', 'generation'), catalog)
const operation = process.argv[2] || 'status', profileId = process.argv[3] || 'fl2va-int8'
const controller = new AbortController()
process.once('SIGINT', () => controller.abort(new Error('用户取消下载')))
process.once('SIGTERM', () => controller.abort(new Error('下载进程结束')))
const size = value => `${(value / 1_000_000_000).toFixed(2)} GB`

if (operation === 'status') {
  for (const profile of repository.catalog.profiles) {
    const status = await repository.status(profile.id)
    console.log(`${profile.name}: ${status.ready ? '已校验' : '未完成'} · ${size(status.installedBytes)} / ${size(status.totalBytes)}`)
  }
} else if (operation === 'install') {
  const profile = repository.profile(profileId)
  console.log(`准备安装 ${profile.name}，完整文件 ${size(profile.bytes)}。国内 ModelScope 为第一下载源。`)
  let lastLine = 0
  const result = await repository.install(profileId, progress => {
    if (Date.now() - lastLine < 1000 && progress.stage === 'downloading') return
    lastLine = Date.now()
    const percent = (100 * progress.profileCompletedBytes / progress.profileTotalBytes).toFixed(1)
    console.log(`${percent}% · ${progress.stage === 'checking' ? '检查' : progress.stage === 'verifying' ? '校验' : '下载'} · ${progress.fileName} · ${new URL(progress.source).hostname}`)
  }, controller.signal)
  console.log(`安装完成：${size(result.installedBytes)}，所有文件 SHA-256 已通过。`)
} else if (operation === 'verify') {
  const valid = await repository.verify(profileId, controller.signal)
  if (!valid) throw new Error('模型文件缺失、大小不符或 SHA-256 校验失败')
  console.log(`${repository.profile(profileId).name} 校验通过。`)
} else {
  throw new Error('用法：pnpm h3:model:status | pnpm h3:model:install [fl2va-int8|ref2va-int8] | pnpm h3:model:verify [配置]')
}
