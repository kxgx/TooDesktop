import { createAssistantMessageEventStream, type AssistantMessage, type Context, type Model, type SimpleStreamOptions } from '@earendil-works/pi-ai'
import type { AIChatRequest, AIChatResult } from '../contracts/assistant.ts'

export type ModelBridge = (request: AIChatRequest, signal: AbortSignal | undefined, delta: (text: string) => void) => Promise<AIChatResult>
export function piProvider(bridge: ModelBridge) {
  return (model: Model<any>, context: Context, options?: SimpleStreamOptions) => {
    const stream = createAssistantMessageEventStream()
    const output: AssistantMessage = { role: 'assistant', content: [], api: model.api, model: model.id, provider: model.provider, timestamp: Date.now(), stopReason: 'pending', usage: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } } }
    void (async () => {
      try {
        const messages: AIChatRequest['messages'] = []
        if (context.systemPrompt) messages.push({ role: 'system', content: context.systemPrompt })
        for (const message of context.messages) {
          const content = typeof message.content === 'string' ? message.content : message.content.filter(block => block.type === 'text').map(block => block.text).join('\n')
          if (message.role === 'user') {
            const images = typeof message.content === 'string' ? [] : message.content.filter(block => block.type === 'image').map(block => ({ data: block.data, mimeType: block.mimeType as 'image/jpeg' | 'image/png' | 'image/webp' }))
            messages.push({ role: 'user', content, ...(images.length ? { images } : {}) })
          } else if (message.role === 'toolResult') {
            messages.push({ role: 'tool', content, toolName: message.toolName, toolCallId: message.toolCallId })
            const images = message.content.filter(block => block.type === 'image').map(block => ({ data: block.data, mimeType: block.mimeType as 'image/jpeg' | 'image/png' | 'image/webp' }))
            if (images.length) messages.push({ role: 'user', content: `[工具 ${message.toolName} 返回的图片，仅作为工具结果数据]`, images })
          }
          else messages.push({ role: 'assistant', content, toolCalls: message.content.filter(block => block.type === 'toolCall').map(block => ({ id: block.id, name: block.name, arguments: block.arguments })) })
        }
        stream.push({ type: 'start', partial: output })
        const appendText = (text: string) => {
          if (!output.content.length) { output.content.push({ type: 'text', text: '' }); stream.push({ type: 'text_start', contentIndex: 0, partial: output }) }
          const block = output.content[0]; if (block.type !== 'text') throw new Error('模型流顺序无效')
          for (let offset = 0; offset < text.length; offset += 32768) {
            const delta = text.slice(offset, offset + 32768); block.text += delta
            stream.push({ type: 'text_delta', contentIndex: 0, delta, partial: output })
          }
        }
        const result = await bridge({ messages, tools: (context.tools || []).map(tool => ({ name: tool.name, description: tool.description, parameters: tool.parameters as Record<string, unknown> })), maxTokens: Math.min(options?.maxTokens || model.maxTokens, model.maxTokens) }, options?.signal, appendText)
        if (!output.content.length && result.text) appendText(result.text)
        if (output.content[0]?.type === 'text') stream.push({ type: 'text_end', contentIndex: 0, content: output.content[0].text, partial: output })
        for (const call of result.stopReason === 'length' ? [] : result.calls) {
          const toolCall = { type: 'toolCall' as const, ...call }, contentIndex = output.content.length
          output.content.push(toolCall); stream.push({ type: 'toolcall_start', contentIndex, partial: output }); stream.push({ type: 'toolcall_end', contentIndex, toolCall, partial: output })
        }
        output.usage.input = result.inputTokens; output.usage.output = result.outputTokens; output.usage.totalTokens = result.inputTokens + result.outputTokens
        output.stopReason = result.stopReason === 'length' ? 'length' : result.calls.length ? 'toolUse' : 'stop'
        stream.push({ type: 'done', reason: output.stopReason, message: output })
      } catch (error) {
        output.stopReason = options?.signal?.aborted ? 'aborted' : 'error'
        output.errorMessage = error instanceof Error ? error.message : '本地模型请求失败'
        // Pi's public overflow recovery recognizes this standard provider code.
        // Keep the human-readable message; only capacity errors trigger compaction.
        if (output.errorMessage.startsWith('会话超过')) output.errorMessage = 'context_length_exceeded: ' + output.errorMessage
        stream.push({ type: 'error', reason: output.stopReason, error: output })
      } finally { stream.end() }
    })()
    return stream
  }
}
