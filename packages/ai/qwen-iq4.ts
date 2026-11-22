import config from '../../config/models.json' with { type: 'json' }
import files from '../../config/qwen-iq4-files.json' with { type: 'json' }
import { join } from 'node:path'
import { qwenIq4Model } from '../contracts/models.ts'
import type { LlamaDeployment } from './flash-next-service.ts'
import type { FlashNextPaths } from './flash-next-installation.ts'

export function qwenIq4Args(paths: FlashNextPaths, key: string) {
  const c = config.qwenIq4
  return ['--model', join(paths.models, 'Qwen3.8-27B-UD-IQ4_XS.gguf'), '--mmproj', join(paths.models, 'mmproj-F16.gguf'),
    '--alias', c.model, '--host', '127.0.0.1', '--port', new URL(c.endpoint).port, '--api-key', key, '--no-webui', '--offline',
    '--parallel', '1', '--ctx-size', String(c.contextLength), '--threads', String(c.threads), '--threads-batch', String(c.threads),
    '--batch-size', String(c.prefillBatch), '--ubatch-size', String(c.prefillBatch), '--gpu-layers', 'all', '--load-mode', 'mmap',
    '--flash-attn', 'on', '--cache-type-k', 'q8_0', '--cache-type-v', 'q8_0', '--jinja',
    '--chat-template-kwargs', JSON.stringify({ reasoning_effort: c.reasoningEffort }),
    '--temp', '1.0', '--top-p', '0.95', '--top-k', '20', '--min-p', '0', '--repeat-penalty', '1.0', '--log-verbosity', '3']
}
export const qwenIq4Deployment: LlamaDeployment = {
  model: qwenIq4Model, resource: 'qwen-iq4', label: 'Qwen 27B IQ4', files,
  runtime: { label: 'Qwen 27B IQ4', endpoint: config.qwenIq4.endpoint, logName: 'qwen-iq4.log', args: qwenIq4Args }
}
