import { execFile } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'
import { ComfyUIGenerationBackend } from '../packages/integrations/comfyui-generation.ts'

const runFile = promisify(execFile)
const projectRoot = dirname(dirname(fileURLToPath(import.meta.url)))
const generationRoot = join(projectRoot, '.data', 'app', 'generation')
const evidenceRoot = join(projectRoot, '.data', 'evidence', 'h3-generation')
mkdirSync(evidenceRoot, { recursive: true })
const backend = new ComfyUIGenerationBackend(generationRoot, (level, message, details) => console.log(level, message, details || ''), join(projectRoot, 'resources', 'generation-packages'))
const jobId = randomUUID(), startedAt = new Date().toISOString(), started = Date.now()
const gpuSamples = []
let gpuSampling = false
async function sampleGpu() {
  if (gpuSampling) return
  gpuSampling = true
  try {
    const { stdout } = await runFile('nvidia-smi.exe', ['--query-gpu=memory.used,memory.total,utilization.gpu', '--format=csv,noheader,nounits'], { windowsHide: true })
    const [usedMiB, totalMiB, utilizationPercent] = stdout.trim().split(',').map(value => Number(value.trim()))
    if ([usedMiB, totalMiB, utilizationPercent].every(Number.isFinite)) gpuSamples.push({ atSeconds: Number(((Date.now() - started) / 1000).toFixed(1)), usedMiB, totalMiB, utilizationPercent })
  } catch {} finally { gpuSampling = false }
}
await sampleGpu()
const gpuTimer = setInterval(() => { void sampleGpu() }, 1000)
const variant = process.argv[2] === 'ref2va' ? 'ref2va' : 'fl2va'
const fl2vaReportPath = join(evidenceRoot, 'fl2va-result.json')
const referenceImage = join(evidenceRoot, 'first.png')
const referenceVideo = variant === 'ref2va' && existsSync(fl2vaReportPath)
  ? join(projectRoot, JSON.parse(readFileSync(fl2vaReportPath, 'utf8')).output)
  : ''
if (variant === 'ref2va' && (!existsSync(referenceImage) || !existsSync(referenceVideo))) throw new Error('Ref2VA 实测需要先运行 FL2VA 实测并保留首帧证据')
const input = {
  projectId: randomUUID(), nodeId: randomUUID(),
  prompt: variant === 'ref2va' ? '沿用参考视频中的白猫、窗边环境、镜头语言和自然环境声。白猫缓慢抬头看向窗外，窗帘随风摆动，真实细腻，动作连续。' : '一只白色猫咪坐在安静的窗边，缓慢转头看向镜头，窗帘被微风轻轻吹动。自然日光，固定镜头，真实细腻。音频是很轻的风声和远处鸟鸣。',
  variant, durationSeconds: 4, aspectRatio: '1:1', seed: 20260904,
  references: variant === 'ref2va' ? [
    { kind: 'image', assetId: randomUUID(), role: 'reference', path: referenceImage },
    { kind: 'video', assetId: randomUUID(), path: referenceVideo }
  ] : []
}

try {
  const result = await backend.run(jobId, input, progress => console.log(`${Math.round(progress.progress * 100)}% ${progress.stage}`), new AbortController().signal)
  const python = join(generationRoot, 'engines', 'comfyui-0.34.0-win-cu130', 'standalone-env', 'python.exe')
  const inspect = "import av,json,sys,numpy as np;c=av.open(sys.argv[1]);v=next((s for s in c.streams if s.type=='video'),None);a=next((s for s in c.streams if s.type=='audio'),None);frames=list(c.decode(audio=0)) if a else [];samples=np.concatenate([f.to_ndarray().astype(np.float64).reshape(-1) for f in frames]) if frames else np.array([]);print(json.dumps({'durationSeconds':float(c.duration/av.time_base) if c.duration else None,'video':{'width':v.width,'height':v.height,'frames':v.frames,'rate':float(v.average_rate) if v and v.average_rate else None} if v else None,'audio':{'sampleRate':a.sample_rate,'channels':a.channels,'durationSeconds':sum(f.samples for f in frames)/a.sample_rate,'rms':float(np.sqrt(np.mean(samples*samples))) if samples.size else 0} if a else None}))"
  const { stdout } = await runFile(python, ['-s', '-c', inspect, result.path], { windowsHide: true })
  const media = JSON.parse(stdout.trim())
  clearInterval(gpuTimer); await sampleGpu()
  const gpu = gpuSamples.length ? { peakUsedMiB: Math.max(...gpuSamples.map(sample => sample.usedMiB)), totalMiB: gpuSamples[0].totalMiB, peakUtilizationPercent: Math.max(...gpuSamples.map(sample => sample.utilizationPercent)), samples: gpuSamples.length } : null
  const report = { generatedAt: new Date().toISOString(), startedAt, elapsedSeconds: Number(((Date.now() - started) / 1000).toFixed(1)), model: `MiniMax H3 ${variant === 'ref2va' ? 'Ref2VA' : 'FL2VA'} INT8 ConvRot`, engine: 'ComfyUI 0.34.0 / PyTorch 2.12.1+cu130', input, output: relative(projectRoot, result.path), media, gpu }
  writeFileSync(join(evidenceRoot, `${variant}-result.json`), `${JSON.stringify(report, null, 2)}\n`, 'utf8')
  writeFileSync(join(evidenceRoot, 'result.json'), `${JSON.stringify(report, null, 2)}\n`, 'utf8')
  console.log(JSON.stringify(report, null, 2))
} finally {
  clearInterval(gpuTimer)
  await backend.close()
}
