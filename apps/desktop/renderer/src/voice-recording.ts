/**
 * A character's voice recording (R027, user 11-21: 「参考音色要让用户能上传任意音频格式」): any audio Chromium can decode
 * (MP3, M4A/AAC, WAV, FLAC, OGG/Opus, WebM, the sound of an MP4 video) or a recording made in the app becomes one
 * 24 kHz mono 16-bit WAV — what the local clone reads. Silence at both ends is cut; longer audio
 * keeps its first 25 seconds.
 */
export const VOICE_RATE = 24_000
export const VOICE_MIN_SECONDS = 5
export const VOICE_MAX_SECONDS = 30
const KEEP_SECONDS = 25

export type VoiceWav = { base64: string; seconds: number; trimmed: boolean; url: string }

/** Decode, mix down, resample, cut silence and length, encode. Throws a sentence for the user when it cannot. */
export async function toVoiceWav(data: ArrayBuffer): Promise<VoiceWav> {
  let decoded: AudioBuffer
  const context = new AudioContext()
  try { decoded = await context.decodeAudioData(data.slice(0)) }
  catch { throw new Error('这个文件读不出声音。常见的 MP3、M4A、WAV、FLAC、OGG 都可以，也可以直接在这里录一段。') }
  finally { void context.close() }
  if (!decoded.length || decoded.duration < 0.5) throw new Error('这个文件里没有声音。')
  const offline = new OfflineAudioContext(1, Math.ceil(decoded.duration * VOICE_RATE), VOICE_RATE)
  const source = offline.createBufferSource()
  source.buffer = decoded; source.connect(offline.destination); source.start()
  const pcm = (await offline.startRendering()).getChannelData(0)
  const [start, end] = speechBounds(pcm)
  if (end - start < VOICE_MIN_SECONDS * VOICE_RATE) throw new Error(`说话的部分太短了，请用 ${VOICE_MIN_SECONDS} 秒以上的录音。`)
  const longer = end - start > VOICE_MAX_SECONDS * VOICE_RATE
  const kept = pcm.subarray(start, longer ? start + KEEP_SECONDS * VOICE_RATE : end)
  const wav = encodeWav(kept)
  return { base64: toBase64(wav), seconds: kept.length / VOICE_RATE, trimmed: longer, url: URL.createObjectURL(new Blob([wav], { type: 'audio/wav' })) }
}

/** The first and last moments louder than a quiet room, with a little air around them. */
export function speechBounds(pcm: Float32Array): [number, number] {
  const window = Math.round(VOICE_RATE * 0.02), threshold = 0.012, pad = Math.round(VOICE_RATE * 0.15)
  const loud = (i: number) => { let sum = 0; const to = Math.min(pcm.length, i + window); for (let j = i; j < to; j++) sum += pcm[j] * pcm[j]; return Math.sqrt(sum / Math.max(1, to - i)) > threshold }
  let start = 0, end = pcm.length
  while (start < pcm.length && !loud(start)) start += window
  while (end > start && !loud(Math.max(0, end - window))) end -= window
  return [Math.max(0, start - pad), Math.min(pcm.length, end + pad)]
}

export function encodeWav(pcm: Float32Array, rate = VOICE_RATE): Uint8Array<ArrayBuffer> {
  const out = new DataView(new ArrayBuffer(44 + pcm.length * 2))
  const text = (at: number, value: string) => { for (let i = 0; i < value.length; i++) out.setUint8(at + i, value.charCodeAt(i)) }
  text(0, 'RIFF'); out.setUint32(4, 36 + pcm.length * 2, true); text(8, 'WAVE')
  text(12, 'fmt '); out.setUint32(16, 16, true); out.setUint16(20, 1, true); out.setUint16(22, 1, true)
  out.setUint32(24, rate, true); out.setUint32(28, rate * 2, true); out.setUint16(32, 2, true); out.setUint16(34, 16, true)
  text(36, 'data'); out.setUint32(40, pcm.length * 2, true)
  for (let i = 0; i < pcm.length; i++) { const s = Math.max(-1, Math.min(1, pcm[i])); out.setInt16(44 + i * 2, s < 0 ? s * 0x8000 : s * 0x7fff, true) }
  return new Uint8Array(out.buffer)
}

function toBase64(bytes: Uint8Array) {
  let text = ''
  for (let i = 0; i < bytes.length; i += 0x8000) text += String.fromCharCode(...bytes.subarray(i, i + 0x8000))
  return btoa(text)
}

/** In-app recording: the microphone only while recording; stops by itself at the length limit. */
export class VoiceRecorder {
  private recorder?: MediaRecorder
  private stream?: MediaStream
  private chunks: Blob[] = []
  private timer?: ReturnType<typeof setTimeout>
  async start(onAutoStop: () => void) {
    this.stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true } })
    this.chunks = []
    this.recorder = new MediaRecorder(this.stream)
    this.recorder.ondataavailable = e => { if (e.data.size) this.chunks.push(e.data) }
    this.recorder.start()
    this.timer = setTimeout(onAutoStop, VOICE_MAX_SECONDS * 1000)
  }
  async stop(): Promise<ArrayBuffer | undefined> {
    clearTimeout(this.timer)
    const recorder = this.recorder
    if (!recorder) return
    const done = new Promise<void>(resolve => { recorder.onstop = () => resolve() })
    if (recorder.state !== 'inactive') recorder.stop()
    await done
    this.release()
    return new Blob(this.chunks, { type: recorder.mimeType }).arrayBuffer()
  }
  release() { clearTimeout(this.timer); this.stream?.getTracks().forEach(t => t.stop()); this.stream = undefined; this.recorder = undefined }
}

/** What to read aloud: plain everyday sentences with varied tones, about 15 seconds. */
export const voiceScript = '今天天气不错，我们出去走走吧？你最近过得怎么样，有没有遇到开心的事？要是累了，就先休息一会儿，我一直在这里陪着你。'
