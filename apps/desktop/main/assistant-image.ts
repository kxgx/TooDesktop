import { nativeImage, BrowserWindow } from 'electron'

// Windows nativeImage only guarantees PNG/JPEG. Use the bundled Chromium decoder
// for WebP in an isolated, hidden window; no preload, files or network access.
async function decodeWebP(bytes: Buffer) {
  const win = new BrowserWindow({ show: false, skipTaskbar: true, width: 32, height: 32, webPreferences: { sandbox: true, contextIsolation: true, nodeIntegration: false, backgroundThrottling: false } })
  let timer: NodeJS.Timeout | undefined
  try {
    const work = (async () => {
      await win.loadURL('data:text/html,' + encodeURIComponent('<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; img-src data:">'))
      return await win.webContents.executeJavaScript(`(async()=>{const image=new Image();image.src=${JSON.stringify('data:image/webp;base64,' + bytes.toString('base64'))};await image.decode();if(image.naturalWidth*image.naturalHeight>40000000)throw Error('图片超过4000万像素，请缩小后导入');const scale=Math.min(1,1600/Math.max(image.naturalWidth,image.naturalHeight));const c=document.createElement('canvas');c.width=Math.max(1,Math.round(image.naturalWidth*scale));c.height=Math.max(1,Math.round(image.naturalHeight*scale));c.getContext('2d').drawImage(image,0,0,c.width,c.height);return c.toDataURL('image/png').split(',')[1]})()`)
    })()
    const data = await Promise.race([work, new Promise<never>((_, reject) => { timer = setTimeout(() => reject(new Error('图片解码超时')), 15000) })])
    if (typeof data !== 'string' || data.length > 16000000) throw new Error('图片解码结果无效')
    return Buffer.from(data, 'base64')
  } catch { throw new Error('WebP图片解码失败或超过4000万像素，请换一张图片') }
  finally { clearTimeout(timer); if (!win.isDestroyed()) win.destroy() }
}

/** Keep originals as files; only decoded, bounded JPEG pixels enter model context. */
export async function prepareAssistantImage(bytes: Buffer) {
  const png = bytes.subarray(0, 8).equals(Buffer.from([137,80,78,71,13,10,26,10]))
  const jpeg = bytes[0] === 255 && bytes[1] === 216 && bytes[2] === 255
  const webp = bytes.toString('ascii', 0, 4) === 'RIFF' && bytes.toString('ascii', 8, 12) === 'WEBP'
  if (!png && !jpeg && !webp) throw new Error('图片内容不是有效的 PNG、JPEG 或 WebP')
  let image = nativeImage.createFromBuffer(webp ? await decodeWebP(bytes) : bytes)
  if (image.isEmpty()) throw new Error('图片解码失败，请换一张图片')
  const original = image.getSize()
  if (original.width * original.height > 40000000) throw new Error('图片超过4000万像素，请缩小后导入')
  if (Math.max(original.width, original.height) > 1600) image = image.resize(original.width >= original.height ? { width: 1600 } : { height: 1600 })
  let encoded = image.toJPEG(85)
  if (encoded.length > 800000) encoded = image.toJPEG(65)
  const size = image.getSize(), thumbnail = image.resize(size.width >= size.height ? { width: 120 } : { height: 120 }).toJPEG(65)
  return { bytes: encoded, ...size, thumbnail: 'data:image/jpeg;base64,' + thumbnail.toString('base64') }
}
