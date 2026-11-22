import { z } from 'zod'
import type { AIChatRequest, AIChatResult } from '../contracts/assistant.ts'
import type { ModelProfile } from '../contracts/models.ts'
import { consumeChat } from './chat.ts'
import { endpointUrl } from './model-endpoint.ts'
import { MAX_MODEL_STREAM_BYTES, MAX_MODEL_CONTENT_BYTES } from '../contracts/model-budget.ts'

export async function consumeCompletions(body: ReadableStream<Uint8Array>, delta: (text: string) => void, signal: AbortSignal): Promise<AIChatResult> {
  const reader = body.getReader(), decoder = new TextDecoder(), calls = new Map<number, { id: string; name: string; args: string }>()
  let buffer = '', event = '', bytes = 0, contentBytes = 0, done = false, finished = false
  const result: AIChatResult = { text: '', calls: [], inputTokens: 0, outputTokens: 0 }
  const accept = () => {
    const data = event; event = ''; if (!data) return
    if (done) throw new Error('模型接口在结束后继续返回数据')
    if (data.trim() === '[DONE]') { if (!finished) throw new Error('模型接口回复未完整结束'); done = true; return }
    const part = JSON.parse(data); if (part.error) throw new Error('模型接口返回运行错误')
    if (part.usage) { result.inputTokens = Number(part.usage.prompt_tokens) || 0; result.outputTokens = Number(part.usage.completion_tokens) || 0 }
    for (const choice of part.choices || []) {
      if (choice.index !== 0) continue
      if (choice.finish_reason) {
        if (!['stop', 'tool_calls', 'length'].includes(choice.finish_reason)) throw new Error('模型接口回复未完整结束，请缩小任务范围')
        if (choice.finish_reason === 'length') result.stopReason = 'length'
        finished = true
      }
      if (typeof choice.delta?.content === 'string') {
        contentBytes += Buffer.byteLength(choice.delta.content)
        if (contentBytes > MAX_MODEL_CONTENT_BYTES) throw new Error('模型接口正文超过大小限制，请分批生成')
        result.text += choice.delta.content; delta(choice.delta.content)
      }
      for (const fragment of choice.delta?.tool_calls || []) {
        const index = z.number().int().min(0).parse(fragment.index)
        if (!calls.has(index) && calls.size >= 16) throw new Error('模型单次回复提出超过16个工具调用，本批操作尚未执行。请缩小任务范围后继续')
        const call = calls.get(index) || { id: '', name: '', args: '' }
        if (fragment.id) call.id += z.string().max(200).parse(fragment.id)
        if (fragment.function?.name) call.name += z.string().max(80).parse(fragment.function.name)
        if (fragment.function?.arguments) {
          const args = z.string().parse(fragment.function.arguments); contentBytes += Buffer.byteLength(args)
          if (contentBytes > MAX_MODEL_CONTENT_BYTES) throw new Error('模型接口工具参数超过大小限制，请分批生成')
          call.args += args
        }
        calls.set(index, call)
      }
    }
  }
  const line = (value: string) => { if (!value.trim()) accept(); else if (value.startsWith('data:')) event += (event ? '\n' : '') + value.slice(5).trimStart() }
  try {
    while (true) {
      signal.throwIfAborted(); const next = await reader.read(); if (next.done) break
      bytes += next.value.byteLength; if (bytes > MAX_MODEL_STREAM_BYTES) throw new Error('模型接口流数据超过大小限制')
      buffer += decoder.decode(next.value, { stream: true })
      let end: number; while ((end = buffer.indexOf('\n')) >= 0) { line(buffer.slice(0, end).replace(/\r$/, '')); buffer = buffer.slice(end + 1) }
    }
    buffer += decoder.decode(); if (buffer) line(buffer); accept()
    if (!done) throw new Error('模型接口连接提前结束，回复未完成')
    result.calls = result.stopReason === 'length' ? [] : [...calls.values()].map(call => ({ id: call.id, name: call.name, arguments: JSON.parse(call.args || '{}') }))
    return result
  } finally { await reader.cancel().catch(() => {}); reader.releaseLock() }
}
export async function requestEndpointChat(request: AIChatRequest, profile: ModelProfile, key: string | undefined, signal: AbortSignal, delta: (text: string) => void, includeUsage = false, extraHeaders?: Record<string, string>) {
  const ollama = profile.protocol === 'ollama'
  const messages = request.messages.map(message => ollama ? {
    role: message.role, content: message.content, ...(message.images?.length ? { images: message.images.map(image => image.data) } : {}),
    ...(message.toolName ? { tool_name: message.toolName } : {}), ...(message.toolCalls?.length ? { tool_calls: message.toolCalls.map(call => ({ function: { name: call.name, arguments: call.arguments } })) } : {})
  } : {
    role: message.role, content: message.images?.length ? [{ type: 'text', text: message.content }, ...message.images.map(image => ({ type: 'image_url', image_url: { url: 'data:' + image.mimeType + ';base64,' + image.data } }))] : message.content,
    ...(message.toolCallId ? { tool_call_id: message.toolCallId } : {}), ...(message.toolCalls?.length ? { tool_calls: message.toolCalls.map(call => ({ id: call.id, type: 'function', function: { name: call.name, arguments: JSON.stringify(call.arguments) } })) } : {})
  })
  const response = await fetch(endpointUrl(profile, ollama ? 'api/chat' : 'chat/completions'), {
    method: 'POST', redirect: 'error', signal: AbortSignal.any([signal, AbortSignal.timeout(1800000)]),
    headers: { 'Content-Type': 'application/json', ...(key ? { Authorization: 'Bearer ' + key } : {}), ...extraHeaders },
    body: JSON.stringify({ model: profile.model, messages, stream: true, ...(!ollama && includeUsage ? { stream_options: { include_usage: true } } : {}), ...(ollama ? { think: false, options: { num_ctx: profile.contextWindow, num_predict: request.maxTokens } } : { max_tokens: request.maxTokens }),
      ...(request.tools.length ? { tools: request.tools.map(tool => ({ type: 'function', function: tool })) } : {}) })
  })
  if (!response.ok || !response.body) { await response.body?.cancel(); throw new Error('模型接口请求失败（HTTP ' + response.status + '）') }
  return ollama ? consumeChat(response.body, delta, signal) : consumeCompletions(response.body, delta, signal)
}
