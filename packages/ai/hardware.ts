import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { totalmem } from 'node:os'

export type Hardware = { gpu?: string; vramGb?: number; ramGb: number }

/**
 * The best GPU the bundled llama.cpp (Vulkan) can use and its memory: works the same for NVIDIA, AMD and Intel,
 * and is exactly what the local models will run on. Integrated GPUs report shared memory, which is fine for a hint.
 */
export function detectHardware(server: string): Promise<Hardware> {
  const ramGb = Math.round(totalmem() / 1024 ** 3)
  if (!existsSync(server)) return Promise.resolve({ ramGb })
  return new Promise(resolve => execFile(server, ['--list-devices'], { windowsHide: true, timeout: 20000 }, (_error, stdout, stderr) => {
    const devices = [...`${stdout}\n${stderr}`.matchAll(/^\s*\w+\d+:\s*(.+?)\s*\((\d+)\s*MiB/gm)].map(m => ({ name: m[1].trim(), mib: Number(m[2]) }))
    const best = devices.sort((a, b) => b.mib - a.mib)[0]
    resolve(best ? { gpu: best.name, vramGb: Math.round(best.mib / 1024), ramGb } : { ramGb })
  }))
}
