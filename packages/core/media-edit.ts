import type { Asset, MediaEdit } from '../contracts/index.ts'
import { AppError } from './store.ts'

export interface MediaEditPort { derive(edit: MediaEdit): Promise<Asset | { cancelled: true }>; cancel(id: string): void; close(): Promise<void> }
export function validateMediaEdit(asset: Asset, edit: MediaEdit) {
  if (asset.kind === 'audio') throw new AppError('invalid_media', '此操作需要图片或视频')
  if (edit.operation === 'frame' && asset.kind !== 'video') throw new AppError('invalid_media', '截帧需要视频')
  if (edit.operation === 'crop' && (asset.kind !== 'image' || !edit.region)) throw new AppError('invalid_media', '裁图需要图片和裁切范围')
  if (asset.kind === 'video' && edit.startMs >= (asset.durationMs || 0)) throw new AppError('invalid_time', '起始时间必须在视频范围内')
  if (edit.operation === 'trim' && (asset.kind !== 'video' || !edit.endMs || edit.endMs <= edit.startMs || edit.endMs > (asset.durationMs || 0) + 50 || edit.endMs - edit.startMs > 30000 || edit.endMs - edit.startMs < 250)) throw new AppError('invalid_time', '剪辑片段须位于原视频内，长度为 0.25–30 秒')
  if (asset.width * asset.height > 33554432) throw new AppError('media_size', '当前媒体处理支持不超过 3200 万像素的画面')
}
