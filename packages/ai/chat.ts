import { randomUUID } from 'node:crypto'
import { z } from 'zod'
import modelConfig from '../../config/models.json' with { type: 'json' }
import { MAX_MODEL_STREAM_BYTES, MAX_MODEL_CONTENT_BYTES } from '../contracts/model-budget.ts'
import type { AIChatRequest, AIChatResult } from '../contracts/assistant.ts'
import { MODEL, MODEL_ENDPOINT, MODEL_CONTEXT, localUrl } from '../integrations/local-model.ts'

const chunkSchema = z.object({
  error: z.string().optional(), done: z.boolean().optional(), done_reason: z.string().optional(),
  prompt_eval_count: z.number().optional(), eval_count: z.number().optional(),
  message: z.object({ content: z.string().optional(), tool_calls: z.array(z.object({ function: z.object({ name: z.string(), arguments: z.record(z.string(), z.unknown()) }) })).optional() }).optional()
})
/** Ollama NDJSON parser. A disconnected/truncated stream must never look like success. */
export async function consumeChat(body: ReadableStream<Uint8Array>, delta: (text: string) => void, signal: AbortSignal): Promise<AIChatResult> {
  const reader = body.getReader(), decoder = new TextDecoder()
  let buffer = '', done = false, bytes = 0, contentBytes = 0
  const result: AIChatResult = { text: '', calls: [], inputTokens: 0, outputTokens: 0 }
  const accept = (line: string) => {
    if (!line.trim()) return
    if (done) throw new Error('本地模型在结束后继续返回数据')
    const chunk = chunkSchema.parse(JSON.parse(line))
    if (chunk.error) throw new Error('本地模型流返回运行错误')
    if (chunk.message?.content) {
      contentBytes += Buffer.byteLength(chunk.message.content)
      if (contentBytes > MAX_MODEL_CONTENT_BYTES) throw new Error('本地模型正文超过大小限制，请分批生成')
      result.text += chunk.message.content; delta(chunk.message.content)
    }
    for (const call of chunk.message?.tool_calls || []) {
      contentBytes += Buffer.byteLength(JSON.stringify(call))
      if (contentBytes > MAX_MODEL_CONTENT_BYTES) throw new Error('本地模型工具参数超过大小限制，请分批生成')
      result.calls.push({ id: randomUUID(), name: call.function.name, arguments: call.function.arguments })
    }
    if (result.calls.length > 16) throw new Error('本次工具调用数量超过限制')
    if (chunk.done) {
      done = true
      result.inputTokens = chunk.prompt_eval_count || 0; result.outputTokens = chunk.eval_count || 0
      if (chunk.done_reason === 'length') { result.stopReason = 'length'; result.calls = [] }
    }
  }
  try {
    while (true) {
      signal.throwIfAborted()
      const next = await reader.read(); if (next.done) break
      bytes += next.value.byteLength; if (bytes > MAX_MODEL_STREAM_BYTES) throw new Error('本地模型流数据超过大小限制')
      buffer += decoder.decode(next.value, { stream: true })
      let newline: number
      while ((newline = buffer.indexOf('\n')) >= 0) { accept(buffer.slice(0, newline)); buffer = buffer.slice(newline + 1) }
    }
    buffer += decoder.decode(); accept(buffer)
    if (!done) throw new Error('本地模型连接提前结束，回复未完成')
    return result
  } finally { await reader.cancel().catch(() => {}); reader.releaseLock() }
}
/**
 * Context size for one request, in three steps. A fixed 131072-token context does not fit a 24 GB GPU next to
 * the 27B weights, so Ollama spilled to the CPU and even a one-line chat took minutes. Short requests (chat)
 * now run fully on the GPU; long assistant sessions still get the full window. Few steps = few model reloads.
 */
export function contextFor(request: AIChatRequest) {
  const need = Math.ceil(request.messages.reduce((sum, m) => sum + m.content.length + (m.images?.length || 0) * 2304, JSON.stringify(request.tools).length) * 1.3) + request.maxTokens + 1024
  return [8192, 32768].find(size => size >= need && size <= MODEL_CONTEXT) ?? MODEL_CONTEXT
}
export async function requestChat(request: AIChatRequest, signal: AbortSignal, delta: (text: string) => void) {
  const response = await fetch(new URL('/api/chat', localUrl(MODEL_ENDPOINT)), {
    method: 'POST', redirect: 'error', signal,
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ model: MODEL, stream: true, think: false,
      messages: request.messages.map(message => ({ role: message.role, content: message.content, ...(message.images?.length ? { images: message.images.map(image => image.data) } : {}), ...(message.toolName ? { tool_name: message.toolName } : {}), ...(message.toolCalls?.length ? { tool_calls: message.toolCalls.map(call => ({ function: { name: call.name, arguments: call.arguments } })) } : {}) })),
      ...(request.tools.length ? { tools: request.tools.map(tool => ({ type: 'function', function: tool })) } : {}),
      options: { temperature: 0.2, num_ctx: contextFor(request), num_batch: modelConfig.language.prefillBatch, num_predict: request.maxTokens }
    })
  })
  if (!response.ok || !response.body) { await response.body?.cancel(); throw new Error(`本地模型连接失败（HTTP ${response.status}）`) }
  return consumeChat(response.body, delta, signal)
}
