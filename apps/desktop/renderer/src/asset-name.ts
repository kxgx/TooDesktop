import type { Asset } from '../../../../packages/contracts/index.ts'

/** A name people can read: machine file names (uuid / camera numbers) become “AI 生成 · 11月13日 09:30”. */
export function friendlyAssetName(asset: Asset) {
  const base = asset.name.replace(/\.[^.]+$/, '')
  if (!/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}|^\d{8}[-_]?\d{4,6}$|^(?:IMG|VID|DSC)[-_]?\d+$/i.test(base)) return base
  const day = new Date(asset.createdAt), pad = (n: number) => String(n).padStart(2, '0')
  const when = Number.isNaN(day.getTime()) ? '未命名' : `${day.getMonth() + 1}月${day.getDate()}日 ${pad(day.getHours())}:${pad(day.getMinutes())}`
  return `${asset.source === 'generated' ? 'AI 生成' : asset.kind === 'video' ? '动态壁纸' : '静态壁纸'} · ${when}`
}
