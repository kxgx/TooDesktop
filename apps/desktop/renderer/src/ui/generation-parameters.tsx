import { Cpu, Ratio, Scan, RefreshCw } from 'lucide-react'
import type { GenerationNode, H3RuntimeStatus } from '../../../../../packages/contracts/index.ts'
import { h3CanvasForRatio, h3Capabilities, h3Models, h3Ratios, h3Resolutions, resolutionLabel } from '../../../../../packages/generation/settings.ts'
import { Modal } from './dialog.tsx'
import { Select } from './select.tsx'
type Generator = Extract<GenerationNode, { kind: 'h3-generate' }>

/** The local engine runs at 512p–1024p. A saved size outside the list stays shown. */
export function GenerationControls({ node, disabled, onChange, onEditStart }: { node: Generator; disabled: boolean; onChange(node: Generator, undoable?: boolean): void; onEditStart(): void }) {
  const size = h3CanvasForRatio(node.aspectRatio, node.resolution)
  const sizes: readonly Generator['resolution'][] = h3Resolutions
  const listed = node.resolution && !sizes.includes(node.resolution) ? [...sizes, node.resolution] : sizes
  return <><div className="generation-options" role="group" aria-label="视频生成选项">
    <label className="generation-model-option"><Select leadingIcon={<Cpu size={14}/>} aria-label="生成模型" title="当前已接入的本地视频模型" disabled={disabled} defaultValue="minimax-h3">{h3Models.map(model => <option key={model.value} value={model.value}>{model.label}</option>)}</Select></label>
    <label><Select leadingIcon={<Ratio size={14}/>} aria-label="视频比例" disabled={disabled} value={node.aspectRatio} onChange={event => onChange({ ...node, aspectRatio: event.target.value as Generator['aspectRatio'] })}>{h3Ratios.map(ratio => <option key={ratio}>{ratio}</option>)}</Select></label>
    <label><Select leadingIcon={<Scan size={14}/>} aria-label="视频分辨率" title={`${size.width} × ${size.height} 像素 · 生成尺寸按 32 像素对齐`} disabled={disabled} value={node.resolution || ''} onChange={event => onChange({ ...node, resolution: (event.target.value || undefined) as Generator['resolution'] })}>{!node.resolution && <option value="">自动</option>}{listed.map(resolution => <option key={resolution} value={resolution}>{resolutionLabel(resolution)}</option>)}</Select></label>
  </div><label className="generation-duration"><span>时长 <output>{node.durationSeconds}<small> 秒</small></output></span><div><small>4s</small><input type="range" aria-label="视频时长" aria-valuetext={`${node.durationSeconds} 秒`} min={4} max={15} step={1} disabled={disabled} value={node.durationSeconds} onPointerDown={onEditStart} onKeyDown={event => { if (['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End', 'PageUp', 'PageDown'].includes(event.key)) { if (!event.repeat) onEditStart(); event.stopPropagation() } }} onChange={event => onChange({ ...node, durationSeconds: Number(event.target.value) }, false)}/><small>15s</small></div></label></>
}

export function GenerationCapability({ node, runtime, disabled, onChange }: { node: Generator; runtime: H3RuntimeStatus; disabled: boolean; onChange(variant: Generator['variant']): void }) {
  return <label className="generation-capability"><Select aria-label="生成能力" title={h3Capabilities.find(capability => capability.value === node.variant)?.description} disabled={disabled} value={node.variant} onChange={event => onChange(event.target.value as Generator['variant'])}>{h3Capabilities.map(capability => <option key={capability.value} value={capability.value} title={capability.description}>{capability.label}{runtime.setup && !runtime.setup.profiles.some(profile => profile.variant === capability.value && profile.ready) ? ' · 待安装' : ''}</option>)}</Select></label>
}

export function GenerationParameters({ node, disabled, onChange, onClose }: { node: Generator; disabled: boolean; onChange(node: Generator): void; onClose(): void }) {
  const size = h3CanvasForRatio(node.aspectRatio, node.resolution)
  return <Modal title="高级生成设置" onClose={onClose} className="parameter-modal"><div className="parameter-body"><p>生成能力在输入框顶部切换；模型、时长、比例和分辨率在底部调整。</p><fieldset disabled={disabled}><label className="parameter-field"><span>随机种子<small>保留相同种子可比较不同描述的效果</small></span><div className="seed-input"><input aria-label="随机种子" type="number" min={0} max={2147483647} value={node.seed} onChange={event => onChange({ ...node, seed: Math.max(0, Math.min(2147483647, Math.round(Number(event.target.value) || 0))) })}/><button className="icon-button" aria-label="生成随机种子" onClick={() => onChange({ ...node, seed: Math.floor(Math.random() * 2147483647) })}><RefreshCw size={14}/></button></div></label></fieldset><p className="generation-output-size">生成尺寸 {size.width} × {size.height} · 时长约 {node.durationSeconds} 秒<br/>尺寸和时长按模型支持的像素与帧数对齐。</p>{disabled && <p>当前任务的参数已冻结。取消或完成后可以继续编辑。</p>}</div><footer className="modal-actions"><span>修改自动保存</span><button className="primary" onClick={onClose}>完成</button></footer></Modal>
}
