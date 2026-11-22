import type { H3RuntimeStatus } from '../contracts/index.ts'
import type { H3GenerationRequest } from './project.ts'

export type GenerationInput = Omit<H3GenerationRequest, 'references'> & { references: (H3GenerationRequest['references'][number] & { path: string })[] }
export type GenerationResult = { path: string; disposable?: boolean }
export type GenerationProgress = { progress: number; stage: string; activity?: boolean; statusUnavailable?: boolean }

export class GenerationCleanupError extends Error {
  constructor(cause: unknown) { super('生成引擎未能完成清理，请关闭应用后重试，并复制诊断信息', { cause }); this.name = 'GenerationCleanupError' }
}

export interface GenerationBackend {
  status(): Promise<H3RuntimeStatus>
  activate(packageId: string): Promise<H3RuntimeStatus>
  run(jobId: string, input: GenerationInput, onProgress: (progress: GenerationProgress) => void, signal: AbortSignal): Promise<GenerationResult>
  close(): Promise<void>
}
