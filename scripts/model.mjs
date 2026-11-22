import { mkdirSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { LocalModelRuntime, localJson, MODEL, MODEL_ENDPOINT, MODEL_CONTEXT } from '../packages/integrations/local-model.ts'

const root = dirname(dirname(fileURLToPath(import.meta.url)))
const runtime = new LocalModelRuntime(root)
process.once('SIGINT', () => { void runtime.stop().finally(() => process.exit(130)) })
process.once('SIGTERM', () => { void runtime.stop().finally(() => process.exit(143)) })

try {
  await runtime.start()
  console.log('Managed Ollama ready. Cloud inference disabled.')
  if (process.argv[2] === 'pull') {
    const response = await fetch(`${MODEL_ENDPOINT}/api/pull`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ model: MODEL, stream: true }) })
    if (!response.ok || !response.body) throw new Error(`Pull failed: ${response.status} ${await response.text()}`)
    let pending = ''; let lastPrint = 0; let lastStatus = ''
    for await (const chunk of response.body.pipeThrough(new TextDecoderStream())) {
      pending += chunk
      const lines = pending.split('\n'); pending = lines.pop() ?? ''
      for (const line of lines) {
        if (!line.trim()) continue
        const item = JSON.parse(line)
        if (item.error) throw new Error(item.error)
        if (Date.now() - lastPrint > 10000 || item.status !== lastStatus) {
          console.log(JSON.stringify({ status: item.status, progress: item.total ? `${(100 * (item.completed ?? 0) / item.total).toFixed(1)}%` : undefined, completed: item.completed, total: item.total }))
          lastPrint = Date.now(); lastStatus = item.status
        }
      }
    }
    const status = await runtime.status()
    if (!status.ready) throw new Error('Pull stream ended without a locally installed model')
    mkdirSync(join(root, '.data'), { recursive: true })
    writeFileSync(join(root, '.data', 'model-installed.json'), JSON.stringify({ verifiedAt: new Date().toISOString(), ...status }, null, 2))
    console.log(JSON.stringify(status))
  } else if (process.argv[2] === 'verify') {
    const status = await runtime.status()
    if (!status.ready) throw new Error('Run model:pull first')
    const metadata = await localJson(MODEL_ENDPOINT, '/api/show', { model: MODEL })
    if (!metadata.capabilities?.includes('tools')) throw new Error('Installed model does not advertise tool support')
    const options = { num_ctx: MODEL_CONTEXT, num_predict: 256, temperature: 0.7, top_p: 0.8, top_k: 20, min_p: 0, repeat_penalty: 1, presence_penalty: 1.5 }
    const chat = await localJson(MODEL_ENDPOINT, '/api/chat', { model: MODEL, messages: [{ role: 'user', content: '你好，用一句中文介绍你能怎样协助 Windows 桌面用户。' }], think: false, stream: false, options }, undefined, 300000)
    console.log('Chinese response:', chat.message.content)
    if (!/[\u4e00-\u9fff]/.test(chat.message.content)) throw new Error('Expected a Chinese answer')
    const messages = [{ role: 'system', content: '需要当前信息时，必须调用提供的工具。不要编造结果。工具返回后用中文报告查询结果。' }, { role: 'user', content: '请查询这台电脑现在的准确时间。请在回答中原样保留工具返回的 localTime 日期和时间字符串。' }]
    const tools = [{ type: 'function', function: { name: 'get_local_time', description: '读取这台电脑的当前时间，返回本地日期、时间、时区。', parameters: { type: 'object', properties: {}, additionalProperties: false } } }, { type: 'function', function: { name: 'list_wallpapers', description: '读取已导入的壁纸素材列表。', parameters: { type: 'object', properties: {}, additionalProperties: false } } }]
    const tool = await localJson(MODEL_ENDPOINT, '/api/chat', { model: MODEL, messages, tools, think: false, stream: false, options }, undefined, 300000)
    const calls = tool.message.tool_calls ?? []
    if (calls.length !== 1 || calls[0].function.name !== 'get_local_time') throw new Error(`Model did not select the correct structured tool: ${JSON.stringify(tool.message)}`)
    console.log('Structured tool call:', JSON.stringify(calls))
    const toolResult = { localTime: new Date().toLocaleString('sv-SE', { timeZone: 'Asia/Shanghai' }), timeZone: 'Asia/Shanghai', utc: new Date().toISOString() }
    const followup = await localJson(MODEL_ENDPOINT, '/api/chat', { model: MODEL, messages: [...messages, tool.message, { role: 'tool', tool_name: 'get_local_time', content: JSON.stringify(toolResult) }], tools, think: false, stream: false, options }, undefined, 300000)
    if (!followup.message.content.trim() || followup.message.tool_calls?.length) throw new Error('Model did not finish after receiving the actual tool result')
    if (!followup.message.content.includes(toolResult.localTime)) throw new Error(`Answer did not preserve the actual tool time: ${followup.message.content}`)
    console.log('Tool result response:', followup.message.content)
    const gpu = await localJson(MODEL_ENDPOINT, '/api/ps')
    const result = { verifiedAt: new Date().toISOString(), model: status.model, capabilities: metadata.capabilities, quantization: metadata.details?.quantization_level, contextLength: MODEL_CONTEXT, chinese: chat.message.content, toolCalls: calls, actualToolResult: toolResult, toolResponse: followup.message.content, tokensPerSecond: chat.eval_count / (chat.eval_duration / 1e9), loadSeconds: chat.load_duration / 1e9, runningModels: gpu.models }
    writeFileSync(join(root, '.data', 'model-verification.json'), JSON.stringify(result, null, 2))
    console.log(JSON.stringify(result))
  } else throw new Error('Usage: model.mjs pull|verify')
} finally { await runtime.stop() }
