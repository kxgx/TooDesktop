export function windowsPEArchitecture(bytes: Uint8Array): 'x64' | 'arm64' {
  if (bytes.byteLength < 64) throw Error('invalid_pe_header')
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  if (view.getUint16(0, true) !== 0x5a4d) throw Error('invalid_pe_header')
  const offset = view.getUint32(0x3c, true)
  if (offset > bytes.byteLength - 24 || view.getUint32(offset, true) !== 0x00004550) throw Error('invalid_pe_header')
  const machine = view.getUint16(offset + 4, true)
  if (machine === 0xaa64) return 'arm64'
  if (machine === 0x8664) return 'x64'
  throw Error('unsupported_pe_architecture')
}
