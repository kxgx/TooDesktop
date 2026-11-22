import { useEffect, useState, type DragEvent } from 'react'
import { ArrowRight, CheckCircle2, CircleDashed, Cpu, Download, ExternalLink, FolderOpen, Loader2, Pause, RefreshCw, Upload } from 'lucide-react'
import type { TulingDownloadPlan, TulingDownloadRow, TulingDownloadState, TulingHardware, TulingImportResult, TulingModelFile, TulingState } from '../../../../packages/contracts/tuling.ts'
import './model-download.css'

/** What each local model is called everywhere (the model list, 设置 → 运行方式, the first-run setup). */
export const modelNames: Record<TulingModelFile['id'], string> = { llm: '对话模型', asr: '语音识别', vad: '语音端点检测', wake: '唤醒词', tts: '角色语音', voice: '备用语音', image: '生图模型' }
type Entry = { id: TulingModelFile['id']; title: string; use: string; folder: string; file: string; size: string; license: string; links: { label: string; url: string }[]; optionalNote?: string }
const ms = (repo: string) => [{ label: 'ModelScope 下载', url: `https://modelscope.cn/models/${repo}/files` }, { label: 'Hugging Face', url: `https://huggingface.co/${repo}` }]

/**
 * The chat model that fits this PC (sizes checked on ModelScope 2026-11-13, all Apache-2.0). A MoE model needs its
 * whole file in GPU memory to answer quickly; smaller GPUs get a dense model that fits.
 */
function chatEntry(hw?: TulingHardware): Entry {
  const base = { id: 'llm' as const, title: modelNames.llm, use: '本地模式下生成角色的回复。', folder: 'llm', license: 'Apache-2.0' }
  const vram = hw?.vramGb ?? 0
  if (vram >= 20) return { ...base, file: 'Qwen3.6-35B-A3B-UD-Q4_K_M.gguf', size: '约 22 GB', links: ms('unsloth/Qwen3.6-35B-A3B-GGUF'), optionalNote: '显存充足，推荐此版本。仅使用在线模式时可不下载。' }
  if (vram >= 8) return { ...base, file: 'Qwen3.5-9B-Q4_K_M.gguf', size: '约 5.7 GB', links: ms('unsloth/Qwen3.5-9B-GGUF'), optionalNote: `按本机显存（${vram} GB）推荐此版本。仅使用在线模式时可不下载。` }
  return { ...base, file: 'Qwen3.5-4B-Q4_K_M.gguf', size: '约 2.7 GB', links: ms('unsloth/Qwen3.5-4B-GGUF'), optionalNote: hw?.gpu ? '显存较小，本地回复较慢，建议使用在线模式（设置 → 运行方式）。' : '未检测到可用显卡，本地回复较慢，建议使用在线模式（设置 → 运行方式）。' }
}

/**
 * The manual way, folded under 一键下载 (R048): every entry names the file, size, license and the official page.
 * Dragging the downloaded files in (or 选择文件) puts them in the right folder and extracts archives, so nobody has
 * to know the folder layout. TooDesktop ships no model weights; 一键下载 fetches the same files from
 * config/local-models.json (pinned, checked) only when the user presses the button.
 */
function entries(hw?: TulingHardware): Entry[] {
  const gpu = (hw?.vramGb ?? 0) >= 6
  return [
    chatEntry(hw),
    { id: 'asr', title: modelNames.asr, use: '将语音转写为文字（Fun-ASR-Nano）。', folder: 'asr', file: 'sherpa-onnx-funasr-nano-2025-12-30.tar.bz2', size: '约 1.3 GB', license: 'Apache-2.0',
      links: [{ label: '官方发布页', url: 'https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models' }], optionalNote: '请下载非 int8 版本：int8 版在部分电脑上无法识别。' },
    { id: 'vad', title: modelNames.vad, use: '判断一句话的开始与结束（Silero VAD）。', folder: 'vad', file: 'silero_vad.onnx', size: '约 0.6 MB', license: 'MIT',
      links: [{ label: '官方发布页', url: 'https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models' }] },
    { id: 'wake', title: modelNames.wake, use: '识别“图零零”等唤醒词。', folder: 'wake', file: 'sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01.tar.bz2', size: '约 31 MB', license: 'Apache-2.0',
      links: [{ label: '官方发布页', url: 'https://github.com/k2-fsa/sherpa-onnx/releases/tag/kws-models' }] },
    { id: 'tts', title: modelNames.tts, use: '以角色音色合成语音（Qwen3-TTS 声音克隆，需要显卡）。', folder: 'tts', file: 'Qwen3-TTS-12Hz-1.7B-Base-Q8_0.gguf 和 mmproj-Qwen3-TTS-12Hz-1.7B-Base-Q8_0.gguf（两个都要）', size: '约 2.3 GB', license: 'Apache-2.0',
      links: ms('ggml-org/Qwen3-TTS-12Hz-1.7B-Base-GGUF'), optionalNote: gpu ? '未放置时使用备用语音。' : '本机显卡性能不足，建议使用备用语音，可不下载此项。' },
    { id: 'voice', title: modelNames.voice, use: '未放置角色语音或没有显卡时，使用通用女声朗读。', folder: 'voice', file: 'vits-melo-tts-zh_en.tar.bz2', size: '约 160 MB', license: 'MIT',
      links: [{ label: '官方发布页', url: 'https://github.com/k2-fsa/sherpa-onnx/releases/tag/tts-models' }], optionalNote: '已放置角色语音时可不下载。' },
    // R060: 本地生图 (Qwen-Image-2.1 Turbo through the bundled stable-diffusion.cpp), only where the GPU has 8 GB or more.
    ...((hw?.vramGb ?? 0) >= 8 ? [{ id: 'image' as const, title: modelNames.image, use: '本地画人设图、换装、头像（Qwen-Image-2.1 Turbo）。', folder: 'image', file: 'qwen-image-2.1-turbo-Q4_K_M.gguf、Qwen3-VL-8B-Instruct-Q4_K_M.gguf、mmproj-F16.gguf、qwen_image_2.1_vae_bf16.safetensors（四个都要）', size: '约 11 GB', license: 'Qwen Research License',
      links: ms('unsloth/Qwen-Image-2.1-Turbo-GGUF'), optionalNote: '仅限个人非商业使用。' }] : []),
  ]
}

const downloadNames: Record<TulingDownloadRow['kind'], string> = { llm: '对话', asr: '听懂你说话', tts: 'TA 的声音', voice: '备用声音', image: '生图' }
const size = (n: number) => n >= 1024 ** 3 ? `${(n / 1024 ** 3).toFixed(1)} GB` : `${Math.max(1, Math.round(n / 1024 ** 2))} MB`
const duration = (seconds: number) => seconds < 90 ? '不到 2 分钟' : seconds < 5400 ? `约 ${Math.round(seconds / 60)} 分钟` : `约 ${(seconds / 3600).toFixed(1)} 小时`

/**
 * 一键下载 (R048, R060): one button downloads, checks and installs what this PC needs (chat model by GPU memory, speech
 * recognition, TA's voice, and the image models with 8 GB or more), with pause / resume; one line says what, how big,
 * how long and where (user 11-22: 「通过一到两个按钮……介绍文字太多，用户不会仔细看的」). Only failures get a line of
 * their own. Progress comes from the main process (state.downloading), so it keeps going when this page closes.
 */
function OneClickDownload({ onChanged }: { onChanged(): void }) {
  const [plan, setPlan] = useState<TulingDownloadPlan>(), [state, setState] = useState<TulingDownloadState>()
  const [busy, setBusy] = useState(false), [error, setError] = useState('')
  async function load() { const r = await window.too.tuling({ type: 'model-download', action: 'plan' }); if (r.ok) { setPlan(r.download); setState(r.state.downloading) } else setError(r.error) }
  useEffect(() => {
    void load()
    let phase: TulingDownloadState['phase'] | undefined
    return window.too.subscribe(e => {
      if (e.type !== 'tuling') return
      const next = e.state.downloading; setState(next)
      if (phase === 'running' && next && next.phase !== 'running') { void load(); onChanged() }
      phase = next?.phase
    })
  }, [])
  async function act(action: 'start' | 'pause') {
    setBusy(true); setError('')
    try { const r = await window.too.tuling({ type: 'model-download', action }); if (!r.ok) setError(r.error); else { if (r.download) setPlan(r.download); setState(r.state.downloading) } }
    finally { setBusy(false) }
  }
  if (!plan) return null
  const running = state?.phase === 'running', active = state && state.phase !== 'done' ? state : undefined
  if (!plan.rows.length && !active) return state?.phase === 'done' ? <section className="model-download done" aria-label="一键下载"><div className="model-download-main"><CheckCircle2 size={18}/><div><strong>本地模型都装好了</strong></div></div></section> : null
  const rows = active?.rows ?? plan.rows
  const total = rows.reduce((n, r) => n + r.bytes, 0), done = rows.reduce((n, r) => n + r.have, 0), left = total - done
  const current = rows.find(r => r.state === 'running' || r.state === 'verifying' || r.state === 'installing')
  const speed = state?.bytesPerSecond ?? 0
  const drive = plan.folder.replace(/[:\\/]+$/, '') + (/^[A-Za-z]:/.test(plan.folder) ? ' 盘' : '')
  const title = running ? '正在下载' : state?.phase === 'paused' ? '已暂停' : state?.phase === 'failed' ? '有几项没下好' : '一键下载本地模型'
  const line = running
    ? current?.state === 'verifying' ? `正在检查${downloadNames[current.kind]}模型` : current?.state === 'installing' ? `正在装好${downloadNames[current.kind]}模型` : speed > 0 ? `${size(done)} / ${size(total)} · 还要${duration(left / speed)}` : '正在连接…'
    : `${[...new Set(rows.map(r => downloadNames[r.kind]))].join('、')} · 共 ${size(left)} · ${duration(left / (10 * 1024 ** 2))} · 存到 ${drive}${rows.some(r => r.kind === 'image') ? ' · 生图模型仅限个人非商业使用' : ''}`
  const failures = [...new Set(rows.filter(r => r.state === 'failed' && r.error).map(r => r.error!))]
  return <section className="model-download" aria-label="一键下载">
    <div className="model-download-main">
      <Download size={18}/>
      <div><strong>{title}</strong><small>{line}</small></div>
      {running ? <button disabled={busy} onClick={() => void act('pause')}><Pause size={14}/>暂停</button>
        : <button className="primary" disabled={busy || !plan.enough} onClick={() => void act('start')}>{busy ? <Loader2 size={14} className="spin"/> : <Download size={14}/>}{state?.phase === 'failed' ? '重试' : done > 0 ? '继续下载' : '开始下载'}</button>}
    </div>
    {(running || done > 0) && <progress max={total} value={done} aria-label="下载进度"/>}
    {!running && !plan.enough && <p className="model-download-warn" role="alert">磁盘空间不够：{drive}只剩 {size(plan.freeBytes)}，还要 {size(plan.needBytes)}</p>}
    {!running && failures.map(text => <p key={text} className="model-download-warn" role="alert">{text}</p>)}
    {error && <p className="model-download-warn" role="alert">{error}</p>}
  </section>
}

export function ModelGuide({ incoming, onIncoming }: { incoming?: string[]; onIncoming?(): void } = {}) {
  const [files, setFiles] = useState<TulingModelFile[]>()
  const [dir, setDir] = useState(''), [hardware, setHardware] = useState<TulingHardware>(), [chatModel, setChatModel] = useState<string>()
  const [busy, setBusy] = useState(false), [dragging, setDragging] = useState(false)
  const [importing, setImporting] = useState<TulingState['importing']>(), [result, setResult] = useState<TulingImportResult>(), [error, setError] = useState('')
  async function check() {
    setBusy(true)
    try { const r = await window.too.tuling({ type: 'model-status' }); if (r.ok) { setFiles(r.files); setDir(r.modelsDir || ''); setHardware(r.hardware); setChatModel(r.chatModel) } }
    finally { setBusy(false) }
  }
  useEffect(() => { void check(); return window.too.subscribe(e => { if (e.type === 'tuling') setImporting(e.state.importing) }) }, [])
  useEffect(() => { if (incoming?.length) { onIncoming?.(); void add(incoming) } }, [incoming])
  async function add(paths?: string[]) {
    setError(''); setResult(undefined)
    const r = await window.too.tuling({ type: 'model-import', ...(paths ? { paths } : {}) })
    if (!r.ok) setError(r.error); else if (r.imported) setResult(r.imported)
    void check()
  }
  function drop(e: DragEvent) {
    e.preventDefault(); setDragging(false)
    const paths = [...e.dataTransfer.files].map(f => window.too.filePath(f)).filter(Boolean)
    if (paths.length) void add(paths)
  }
  const list = entries(hardware)
  const ready = files?.filter(f => f.ready).length ?? 0
  return <div className="model-guide">
    <div className="model-guide-head">
      <div><strong>{files ? `${ready} / ${list.length} 已就绪` : '正在检查…'}</strong>
        {hardware && <small className="model-guide-hw"><Cpu size={13}/>本机：{hardware.gpu ? `${hardware.gpu} · ${hardware.vramGb} GB 显存` : '未检测到可用显卡'}{hardware.ramGb ? ` · ${hardware.ramGb} GB 内存` : ''}</small>}
      </div>
      <button onClick={() => void window.too.tuling({ type: 'open-models' })}><FolderOpen size={15}/>打开模型文件夹</button>
      <button disabled={busy} onClick={() => void check()}><RefreshCw size={15}/>重新检测</button>
    </div>
    <OneClickDownload onChanged={() => void check()}/>
    <details className="model-guide-manual" open={!!importing || !!result}>
      <summary>自己下载、拖入文件（已经下好了文件时用）</summary>
    <div className={`model-guide-drop ${dragging ? 'over' : ''} ${importing ? 'busy' : ''}`} onDragOver={e => { e.preventDefault(); setDragging(true) }} onDragLeave={() => setDragging(false)} onDrop={drop}>
      {importing ? <><strong>{importing.stage}</strong><progress max={1} value={importing.progress} aria-label="放入进度"/><small>{importing.name}</small></>
        : <><Upload size={22}/><strong>拖入模型包或已下载的文件</strong><small>无需解压，将自动识别并放到对应位置。模型包也可拖到窗口任意位置。</small><button className="primary" onClick={() => void add()}>导入模型包…</button></>}
    </div>
    {result && <div className="model-guide-result" role="status">
      {result.imported.length > 0 && <p>已导入：{[...new Set(result.imported.map(i => i.name))].join('、')}</p>}
      {result.generation && <p>本地视频生成（MiniMax H3）已导入，在“AI 创作”中同意许可后即可使用。</p>}
      {result.skipped.map(s => <p key={s.name} className="skipped">未导入 {s.name}：{s.reason}</p>)}
    </div>}
    {error && <p className="model-guide-result skipped" role="alert">{error}</p>}
    {list.map(item => { const f = files?.find(x => x.id === item.id); return <article key={item.id} className={`model-guide-item ${f?.ready ? 'ready' : ''}`}>
      {f?.ready ? <CheckCircle2 size={20} className="ok"/> : <CircleDashed size={20}/>}
      <div>
        <h4>{item.title}<span>{f?.ready ? '已就绪' : '未就绪'}</span></h4>
        <p>{item.use}</p>
        {item.id === 'llm' && f?.ready && chatModel && <p className="model-guide-note">正在使用：{chatModel}</p>}
        {f && !f.ready && f.missing && /不完整|读不了/.test(f.missing) && <p className="model-guide-note warn">{f.missing}</p>}
        <dl><dt>文件</dt><dd>{item.file}</dd><dt>大小</dt><dd>{item.size}</dd><dt>许可</dt><dd>{item.license}</dd></dl>
        {item.optionalNote && <p className="model-guide-note">{item.optionalNote}</p>}
        <div className="model-guide-links">{item.links.map(l => <a key={l.url} href={l.url} target="_blank" rel="noreferrer">{l.label}<ExternalLink size={12}/></a>)}</div>
      </div>
    </article> })}
    </details>
    {dir && <p className="model-guide-dir">模型文件夹：<code>{dir}</code></p>}
  </div>
}

/** 设置 → 运行方式 (本地): how many local models are in place, what is missing, and the way to the full list. */
export function ModelSummary({ onManage }: { onManage(): void }) {
  const [files, setFiles] = useState<TulingModelFile[]>()
  useEffect(() => { void window.too.tuling({ type: 'model-status' }).then(r => { if (r.ok) setFiles(r.files) }) }, [])
  const missing = files?.filter(f => !f.ready) ?? []
  return <div className={`model-summary ${files && !missing.length ? 'ready' : ''}`}>
    {!files ? <Loader2 size={18} className="spin"/> : missing.length ? <CircleDashed size={18}/> : <CheckCircle2 size={18} className="ok"/>}
    <div>
      <strong>{files ? `本地模型 ${files.length - missing.length} / ${files.length} 已就绪` : '正在检查本地模型…'}</strong>
      {files && <small>{missing.length ? `未就绪：${missing.map(f => modelNames[f.id]).join('、')}` : '对话、语音识别与语音合成均在本机运行'}</small>}
    </div>
    <button onClick={onManage}>{missing.length ? '下载与导入' : '管理模型'}<ArrowRight size={14}/></button>
  </div>
}
