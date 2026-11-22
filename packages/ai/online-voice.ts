import { readFile, writeFile } from 'node:fs/promises'
import type { TulingOnlineSpeech } from '../contracts/tuling.ts'

/**
 * Online speech over the OpenAI audio protocol, which most providers follow (硅基流动, OpenAI, and any 自定义
 * service with the same endpoints): POST {baseUrl}/audio/transcriptions (multipart WAV) -> { text },
 * POST {baseUrl}/audio/speech { model, input, voice, response_format: "wav" } -> WAV bytes.
 * Errors never include the key, the URL or the provider's response body.
 */
const endpoint = (s: TulingOnlineSpeech, path: string) => s.baseUrl.replace(/\/+$/, '') + path
const headers = (key: string | undefined, extra: Record<string, string> = {}) => ({ ...extra, ...(key ? { Authorization: `Bearer ${key}` } : {}) })
function check(s: TulingOnlineSpeech) {
  if (!s.baseUrl) throw Error('还没有填在线语音的接口地址')
  if (!s.model) throw Error('还没有填在线语音的模型名')
}
function failure(status: number, what: string) {
  if (status === 401 || status === 403) return Error(`${what}：密钥不对或没有权限（HTTP ${status}）`)
  if (status === 404) return Error(`${what}：接口地址或模型名不对（HTTP 404）`)
  if (status === 429) return Error(`${what}：请求太频繁或额度用完了（HTTP 429）`)
  return Error(`${what}：服务返回错误（HTTP ${status}）`)
}
const network = (error: unknown, what: string) => error instanceof Error && error.name === 'AbortError' ? error : Error(`${what}：连不上服务，请检查网络和接口地址`)

export async function transcribeOnline(s: TulingOnlineSpeech, key: string | undefined, wavPath: string, signal: AbortSignal, request: typeof fetch = fetch) {
  check(s)
  const form = new FormData()
  form.append('file', new Blob([new Uint8Array(await readFile(wavPath))], { type: 'audio/wav' }), 'speech.wav')
  form.append('model', s.model)
  let response: Response
  try { response = await request(endpoint(s, '/audio/transcriptions'), { method: 'POST', headers: headers(key), body: form, signal }) }
  catch (error) { throw network(error, '在线语音识别') }
  if (!response.ok) { await response.body?.cancel(); throw failure(response.status, '在线语音识别') }
  const body = await response.json().catch(() => undefined) as { text?: unknown } | undefined
  if (typeof body?.text !== 'string') throw Error('在线语音识别：服务返回的内容不是识别结果')
  return body.text.trim()
}

export async function synthesizeOnline(s: TulingOnlineSpeech, key: string | undefined, text: string, outPath: string, signal: AbortSignal, request: typeof fetch = fetch): Promise<void> {
  check(s)
  let response: Response
  try {
    response = await request(endpoint(s, '/audio/speech'), {
      method: 'POST', signal, headers: headers(key, { 'Content-Type': 'application/json' }),
      body: JSON.stringify({ model: s.model, input: text, ...(s.voice ? { voice: s.voice } : {}), response_format: 'wav' }),
    })
  } catch (error) { throw network(error, '在线语音合成') }
  if (!response.ok) { await response.body?.cancel(); throw failure(response.status, '在线语音合成') }
  const bytes = Buffer.from(await response.arrayBuffer())
  if (bytes.length < 44 || bytes.toString('ascii', 0, 4) !== 'RIFF' || bytes.toString('ascii', 8, 12) !== 'WAVE') throw Error('在线语音合成：服务没有返回 WAV 音频，请换一个支持 wav 的模型或服务')
  await writeFile(outPath, bytes)
}
