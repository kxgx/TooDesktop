import { BrowserWindow, nativeImage, type NativeImage } from 'electron'
import { execFile } from 'node:child_process'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, extname, join } from 'node:path'

/**
 * R055: pictures in every common format. Windows nativeImage only reads PNG / JPEG, so anything else is decoded by the
 * bundled Chromium (WebP, GIF, BMP, AVIF, ICO) in an isolated hidden window, or by Windows' own imaging (WIC: TIFF,
 * HEIC / HEIF when the system has the HEIF extension). The library keeps PNG / JPEG / WebP files as they are and stores
 * every other format as a converted PNG.
 */
export const pictureExtensions = ['png', 'jpg', 'jpeg', 'jfif', 'webp', 'gif', 'bmp', 'avif', 'ico', 'tif', 'tiff', 'heic', 'heif']
/** Formats the library stores unchanged. */
export const storedPictureExtensions = ['png', 'jpg', 'jpeg', 'webp']
const chromiumTypes: Record<string, string> = { png: 'image/png', jpg: 'image/jpeg', jpeg: 'image/jpeg', jfif: 'image/jpeg', webp: 'image/webp', gif: 'image/gif', bmp: 'image/bmp', avif: 'image/avif', ico: 'image/x-icon' }
const windowsOnly = new Set(['tif', 'tiff', 'heic', 'heif'])
const MAX_SIDE = 8192, MAX_PIXELS = 40_000_000
const ext = (path: string) => extname(path).slice(1).toLowerCase()

/** The user-facing reason a picture could not be read (no paths, no stack). */
export function pictureError(path: string, error?: unknown): string {
  const name = basename(path), e = ext(path)
  if (e === 'heic' || e === 'heif') return `${name}：这台电脑打不开 HEIC 图片。可以在 Microsoft Store 安装「HEIF 图像扩展」，或把它另存为 JPG / PNG 后再导入`
  if (error instanceof Error && /4000万像素/.test(error.message)) return `${name}：图片超过 4000 万像素，请缩小后再导入`
  return `${name}：图片打不开，可能已损坏，或不是支持的格式（支持 PNG、JPG、WebP、GIF、BMP、AVIF、ICO、TIFF、HEIC）`
}

async function chromiumToPng(bytes: Buffer, type: string): Promise<Buffer> {
  const win = new BrowserWindow({ show: false, skipTaskbar: true, width: 32, height: 32, webPreferences: { sandbox: true, contextIsolation: true, nodeIntegration: false, backgroundThrottling: false } })
  let timer: NodeJS.Timeout | undefined
  try {
    const work = (async () => {
      await win.loadURL('data:text/html,' + encodeURIComponent('<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; img-src data:">'))
      return await win.webContents.executeJavaScript(`(async()=>{const image=new Image();image.src=${JSON.stringify(`data:${type};base64,${bytes.toString('base64')}`)};await image.decode();const w=image.naturalWidth,h=image.naturalHeight;if(!w||!h)throw Error('empty');if(w*h>${MAX_PIXELS})throw Error('图片超过4000万像素');const scale=Math.min(1,${MAX_SIDE}/Math.max(w,h));const c=document.createElement('canvas');c.width=Math.max(1,Math.round(w*scale));c.height=Math.max(1,Math.round(h*scale));c.getContext('2d').drawImage(image,0,0,c.width,c.height);return c.toDataURL('image/png').split(',')[1]})()`)
    })()
    const data = await Promise.race([work, new Promise<never>((_, reject) => { timer = setTimeout(() => reject(new Error('图片解码超时')), 20000) })])
    if (typeof data !== 'string' || !data.length) throw new Error('图片解码结果无效')
    return Buffer.from(data, 'base64')
  } finally { clearTimeout(timer); if (!win.isDestroyed()) win.destroy() }
}

/** Windows Imaging Component through PowerShell's WPF decoder; the paths travel in the environment, never the script. */
const wicScript = "$ErrorActionPreference='Stop';Add-Type -AssemblyName PresentationCore;$s=[IO.File]::OpenRead($env:TOO_IMG_IN);try{$d=[Windows.Media.Imaging.BitmapDecoder]::Create($s,[Windows.Media.Imaging.BitmapCreateOptions]::None,[Windows.Media.Imaging.BitmapCacheOption]::OnLoad);$f=$d.Frames[0];if($f.PixelWidth*$f.PixelHeight -gt " + MAX_PIXELS + "){throw 'TOO_BIG'};$e=New-Object Windows.Media.Imaging.PngBitmapEncoder;$e.Frames.Add([Windows.Media.Imaging.BitmapFrame]::Create($f));$o=[IO.File]::Create($env:TOO_IMG_OUT);try{$e.Save($o)}finally{$o.Close()}}finally{$s.Close()}"
async function windowsToPng(path: string): Promise<Buffer> {
  const dir = await mkdtemp(join(tmpdir(), 'too-picture-')), out = join(dir, 'out.png')
  try {
    const shell = join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'WindowsPowerShell', 'v1.0', 'powershell.exe')
    await new Promise<void>((resolve, reject) => execFile(shell, ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-Command', wicScript], { windowsHide: true, timeout: 30000, env: { ...process.env, TOO_IMG_IN: path, TOO_IMG_OUT: out } }, (error, _stdout, stderr) => error ? reject(new Error(/TOO_BIG/.test(String(stderr)) ? '图片超过4000万像素' : 'Windows 无法解码这张图片')) : resolve()))
    const png = await readFile(out)
    if (!png.length) throw new Error('Windows 无法解码这张图片')
    return png
  } finally { await rm(dir, { recursive: true, force: true }) }
}

/** Any supported picture file as PNG bytes. */
export async function pictureToPng(path: string): Promise<Buffer> {
  const e = ext(path)
  if (!pictureExtensions.includes(e)) throw new Error(pictureError(path))
  if (windowsOnly.has(e)) return windowsToPng(path)
  try { return await chromiumToPng(await readFile(path), chromiumTypes[e]) }
  catch (error) { if (error instanceof Error && /4000万像素/.test(error.message)) throw error; return windowsToPng(path) }
}

/** A picture as a nativeImage: directly for PNG / JPEG, decoded first for the other formats. */
export async function readPicture(path: string): Promise<NativeImage> {
  const direct = nativeImage.createFromPath(path)
  if (!direct.isEmpty()) return direct
  const image = nativeImage.createFromBuffer(await pictureToPng(path))
  if (image.isEmpty()) throw new Error('图片无法解码')
  return image
}

/**
 * A file the library can take: PNG / JPEG / WebP as it is, any other picture converted to a PNG with the same name in a
 * temporary folder (call cleanup after importing).
 */
export async function importablePicture(path: string): Promise<{ path: string; cleanup(): Promise<void> }> {
  if (!pictureExtensions.includes(ext(path)) || storedPictureExtensions.includes(ext(path))) return { path, cleanup: async () => {} }
  const png = await pictureToPng(path)
  const dir = await mkdtemp(join(tmpdir(), 'too-import-')), out = join(dir, `${basename(path, extname(path)).slice(0, 200) || 'picture'}.png`)
  await writeFile(out, png)
  return { path: out, cleanup: () => rm(dir, { recursive: true, force: true }) }
}
