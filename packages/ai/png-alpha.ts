import { readFile, rename, writeFile } from 'node:fs/promises'
import { deflateSync, inflateSync } from 'node:zlib'

const SIGNATURE = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])
const crcTable = Array.from({ length: 256 }, (_, n) => { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; return c >>> 0 })
const crc32 = (bytes: Buffer) => { let c = 0xffffffff; for (const b of bytes) c = crcTable[(c ^ b) & 0xff] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0 }
function chunk(type: string, data: Buffer) {
  const head = Buffer.alloc(8); head.writeUInt32BE(data.length, 0); head.write(type, 4, 'ascii')
  const crc = Buffer.alloc(4); crc.writeUInt32BE(crc32(Buffer.concat([head.subarray(4), data])), 0)
  return Buffer.concat([head, data, crc])
}

/** Decode an 8-bit RGBA or RGB, non-interlaced PNG to RGBA pixels (alpha 255 for RGB); undefined for any other kind. */
export function decodeRgba(png: Buffer): { width: number; height: number; pixels: Buffer; alpha: boolean } | undefined {
  if (!png.subarray(0, 8).equals(SIGNATURE)) return undefined
  let at = 8, width = 0, height = 0, channels = 0
  const idat: Buffer[] = []
  while (at + 8 <= png.length) {
    const length = png.readUInt32BE(at), type = png.toString('ascii', at + 4, at + 8), data = png.subarray(at + 8, at + 8 + length)
    if (type === 'IHDR') {
      width = data.readUInt32BE(0); height = data.readUInt32BE(4)
      channels = data[9] === 6 ? 4 : data[9] === 2 ? 3 : 0
      if (data[8] !== 8 || !channels || data[12] !== 0) return undefined   // 8-bit RGBA / RGB, no interlace
    } else if (type === 'IDAT') idat.push(data)
    else if (type === 'IEND') break
    at += 12 + length
  }
  if (!width || !height || !idat.length) return undefined
  const raw = inflateSync(Buffer.concat(idat)), stride = width * channels, rows = Buffer.alloc(stride * height)
  for (let y = 0; y < height; y++) {
    const filter = raw[y * (stride + 1)], line = raw.subarray(y * (stride + 1) + 1, (y + 1) * (stride + 1)), row = y * stride
    for (let x = 0; x < stride; x++) {
      const a = x >= channels ? rows[row + x - channels] : 0, b = y ? rows[row - stride + x] : 0, c = x >= channels && y ? rows[row - stride + x - channels] : 0
      let v = line[x]
      if (filter === 1) v += a
      else if (filter === 2) v += b
      else if (filter === 3) v += (a + b) >> 1
      else if (filter === 4) { const p = a + b - c, pa = Math.abs(p - a), pb = Math.abs(p - b), pc = Math.abs(p - c); v += pa <= pb && pa <= pc ? a : pb <= pc ? b : c }
      rows[row + x] = v & 0xff
    }
  }
  if (channels === 4) return { width, height, pixels: rows, alpha: true }
  const pixels = Buffer.alloc(width * height * 4)
  for (let p = 0; p < width * height; p++) { rows.copy(pixels, p * 4, p * 3, p * 3 + 3); pixels[p * 4 + 3] = 255 }
  return { width, height, pixels, alpha: false }
}

export function encodeRgba(width: number, height: number, pixels: Buffer) {
  const stride = width * 4, raw = Buffer.alloc((stride + 1) * height)
  for (let y = 0; y < height; y++) pixels.copy(raw, y * (stride + 1) + 1, y * stride, (y + 1) * stride)   // filter 0
  const ihdr = Buffer.alloc(13); ihdr.writeUInt32BE(width, 0); ihdr.writeUInt32BE(height, 4); ihdr[8] = 8; ihdr[9] = 6
  return Buffer.concat([SIGNATURE, chunk('IHDR', ihdr), chunk('IDAT', deflateSync(raw, { level: 6 })), chunk('IEND', Buffer.alloc(0))])
}

/**
 * Qwen-Image-2.1's transparent pictures have soft, half-transparent edges and glow (R060, measured): stretch alpha so
 * below `low` is clear and above `high` is solid. Returns whether the picture was an RGBA PNG it could change.
 */
export function tightenAlpha(pixels: Buffer, low = 64, high = 192) {
  for (let i = 3; i < pixels.length; i += 4) pixels[i] = Math.max(0, Math.min(255, Math.round((pixels[i] - low) * 255 / (high - low))))
}
export async function tightenPngAlpha(path: string) {
  const image = decodeRgba(await readFile(path))
  if (!image?.alpha) return false
  tightenAlpha(image.pixels)
  await writeFile(path + '.alpha', encodeRgba(image.width, image.height, image.pixels))
  await rename(path + '.alpha', path)
  return true
}
