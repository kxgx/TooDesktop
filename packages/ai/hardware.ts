import { coreHardware } from './core-bridge.ts'

export type Hardware = { gpu?: string; vramGb?: number; ramGb: number; dedicated?: boolean; source?: string; llamaDevices?: unknown[] }

/**
 * The best GPU on this PC and its memory, picked by the core from DXGI adapters by dedicated video memory (so an
 * integrated GPU's shared memory never outranks a real card). Integrated-only PCs report the shared-memory pick
 * with `dedicated: false`. llamaServer only adds llamaDevices for cross-reference when it is present.
 */
export function detectHardware(server: string): Promise<Hardware> {
  return coreHardware(server)
}
