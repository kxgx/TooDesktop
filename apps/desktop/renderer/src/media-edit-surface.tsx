import { useEffect } from 'react'
import type { SurfacePayload } from '../../../../packages/contracts/index.ts'

/** Isolated decoder/encoder. No filesystem paths or generation engine are exposed. */
export function MediaEditSurface({ payload }: { payload: Extract<SurfacePayload, { kind: 'media-edit' }> }) {
  useEffect(() => {
    const { asset, edit } = payload
    const video = document.createElement('video'), image = new Image()
    let recorder: MediaRecorder | undefined, timer: ReturnType<typeof setInterval> | undefined, stream: MediaStream | undefined
    const once = (element: EventTarget, name: string) => new Promise<void>((resolve, reject) => {
      const done = () => { element.removeEventListener('error', fail); resolve() }
      const fail = () => { element.removeEventListener(name, done); reject(new Error('媒体解码失败')) }
      element.addEventListener(name, done, { once: true }); element.addEventListener('error', fail, { once: true })
    })
    async function run() {
      let source: CanvasImageSource
      if (asset.kind === 'image') { image.crossOrigin = 'anonymous'; const loaded = once(image, 'load'); image.src = asset.url; await loaded; source = image }
      else {
        video.crossOrigin = 'anonymous'; video.preload = 'auto'; video.playsInline = true
        document.body.append(video)
        const loaded = once(video, 'loadeddata'); video.src = asset.url; await loaded
        if (edit.startMs > 0) { const sought = once(video, 'seeked'); video.currentTime = edit.startMs / 1000; await sought }
        source = video
      }
      if (edit.operation !== 'trim') {
        const region = edit.region || { x: 0, y: 0, width: 1, height: 1 }, canvas = document.createElement('canvas')
        canvas.width = Math.max(1, Math.round(asset.width * region.width)); canvas.height = Math.max(1, Math.round(asset.height * region.height))
        canvas.getContext('2d')!.drawImage(source, region.x * asset.width, region.y * asset.height, region.width * asset.width, region.height * asset.height, 0, 0, canvas.width, canvas.height)
        const blob = await new Promise<Blob>((resolve, reject) => canvas.toBlob(value => value ? resolve(value) : reject(new Error('图片编码失败')), 'image/png'))
        window.too.media({ type: 'derived', bytes: new Uint8Array(await blob.arrayBuffer()) }); return
      }
      const mimeType = ['video/webm;codecs=vp9,opus', 'video/webm;codecs=vp8,opus', 'video/webm'].find(type => MediaRecorder.isTypeSupported(type))
      if (!mimeType) throw new Error('当前设备没有可用的视频编码器')
      stream = (video as HTMLVideoElement & { captureStream(): MediaStream }).captureStream()
      if (!stream.getVideoTracks().length) throw new Error('视频轨道无法读取')
      const chunks: Blob[] = []; let bytes = 0
      recorder = new MediaRecorder(stream, { mimeType, videoBitsPerSecond: 12000000 })
      const recorded = new Promise<Blob>((resolve, reject) => {
        recorder!.ondataavailable = event => { bytes += event.data.size; if (bytes > 256 * 1024 * 1024) { reject(new Error('剪辑结果超过 256 MB，请缩短片段')); recorder?.stop() } else chunks.push(event.data) }
        recorder!.onerror = () => reject(new Error('视频编码失败'))
        recorder!.onstop = () => resolve(new Blob(chunks, { type: mimeType }))
      })
      const stop = () => { if (recorder?.state === 'recording') recorder.stop(); video.pause(); if (timer) clearInterval(timer) }
      recorder.start(250); await video.play()
      timer = setInterval(() => { if (video.currentTime * 1000 >= edit.endMs! || video.ended) stop() }, 10)
      const blob = await recorded
      window.too.media({ type: 'derived', bytes: new Uint8Array(await blob.arrayBuffer()) })
    }
    void run().catch(error => window.too.media({ type: 'error', error: error instanceof Error ? error.message : String(error) }))
    return () => { if (timer) clearInterval(timer); if (recorder?.state === 'recording') recorder.stop(); stream?.getTracks().forEach(track => track.stop()); video.pause(); video.removeAttribute('src'); video.load(); video.remove() }
  }, [payload])
  return null
}
