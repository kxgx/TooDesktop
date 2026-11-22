import { useEffect, useState } from 'react'
import { Crosshair, Minus, Plus, RotateCcw } from 'lucide-react'
import type { MouseAction, MousePoint } from '../../../../packages/contracts/index.ts'
import { insertMousePoint, moveMouseAnchor } from '../../../../packages/events/mouse-editing.ts'

type Props = { action: MouseAction; onChange(points: MousePoint[]): void; onPick(index: number): void; onRecord(): void }
export function MouseInspector({ action, onChange, onPick, onRecord }: Props) {
  const [index, setIndex] = useState(0), current = Math.min(index, action.points.length - 1), point = action.points[current]
  const last = action.points.length - 1, endpoint = current === 0 || current === last
  const stationary = action.points.every(p => p.x === action.points[0].x && p.y === action.points[0].y)
  useEffect(() => setIndex(0), [action.id])
  function coordinate(index: number, axis: 'x' | 'y', value: string, group = true) {
    if (!value.trim() || !Number.isFinite(Number(value))) return
    const next = { ...action.points[index], [axis]: Math.max(0, Math.min(1, Number(value) / 100)) }
    onChange(group ? moveMouseAnchor(action.points, index, next) : action.points.map((p, i) => i === index ? next : p))
  }
  const target = (index: number, label: string) => <div className="mouse-anchor-fields"><div><strong>{label}</strong><button aria-label={`在画面选择鼠标${label}`} title={`在画面选择${label}`} onClick={() => onPick(index)}><Crosshair size={14}/>画面选点</button></div><div className="region-fields">{(['x', 'y'] as const).map(axis => <label key={axis}>{axis === 'x' ? '水平 X' : '垂直 Y'}<input aria-label={`鼠标${label}${axis}`} key={`${action.id}:${index}:${axis}:${action.points[index][axis]}`} type="number" min={0} max={100} step={.1} defaultValue={Number((action.points[index][axis] * 100).toFixed(1))} onBlur={e => coordinate(index, axis, e.target.value)} onKeyDown={e => { if (e.key === 'Enter') e.currentTarget.blur() }}/></label>)}</div></div>
  return <>
    <p className="library-footnote">拖动画面中的起点、终点。坐标为整个桌面的百分比。</p>
    {target(0, stationary ? '点击位置' : '起点')}{!stationary && target(last, '终点')}
    <details className="mouse-keyframes"><summary>关键点与按键 · {action.points.length}</summary>
      <div className="mouse-keyframe-navigation"><button aria-label="上一个鼠标关键点" disabled={!current} onClick={() => setIndex(current - 1)}>‹</button><label>关键点<input aria-label="鼠标关键点序号" type="number" min={1} max={action.points.length} value={current + 1} onChange={e => setIndex(Math.max(0, Math.min(last, Math.round(Number(e.target.value) || 1) - 1)))}/></label><button aria-label="下一个鼠标关键点" disabled={current === last} onClick={() => setIndex(current + 1)}>›</button></div>
      <label className="editor-field">片段内时间（秒）<input aria-label="鼠标关键点时间" type="number" key={`${action.id}:${current}:${point.ms}`} defaultValue={point.ms / 1000} min={(action.points[current - 1]?.ms || 0) / 1000} max={(action.points[current + 1]?.ms ?? action.durationMs) / 1000} step={.01} disabled={current === 0} onBlur={e => {
        if (!e.target.value.trim() || !Number.isFinite(Number(e.target.value))) return
        const ms = Math.max(action.points[current - 1]?.ms || 0, Math.min(action.points[current + 1]?.ms ?? action.durationMs, Math.round(Number(e.target.value) * 1000)))
        onChange(action.points.map((p, i) => i === current ? { ...p, ms } : p))
      }}/></label>
      <div className="region-fields">{(['x', 'y'] as const).map(axis => <label key={axis}>{axis.toUpperCase()} %<input aria-label={`鼠标关键点${axis}`} key={`${current}:${axis}:${point[axis]}`} type="number" min={0} max={100} step={.1} defaultValue={Number((point[axis] * 100).toFixed(1))} onBlur={e => coordinate(current, axis, e.target.value, false)}/></label>)}</div>
      <div className="mouse-button-states" aria-label="关键点按住状态">{([['左键', 1], ['右键', 2]] as const).map(([label, bit]) => <button key={bit} aria-label={`关键点按住${label}`} aria-pressed={Boolean(point.buttons & bit)} disabled={endpoint} className={point.buttons & bit ? 'selected' : ''} onClick={() => onChange(action.points.map((p, i) => i === current ? { ...p, buttons: p.buttons ^ bit } : p))}>{label}{point.buttons & bit ? '按住' : '松开'}</button>)}</div>
      <small>状态保持到下一个关键点；首尾始终松开全部按键。</small>
      <div className="mouse-keyframe-actions"><button aria-label="插入鼠标关键点" disabled={current === last || action.points.length >= 2048} onClick={() => { onChange(insertMousePoint(action, current)); setIndex(current + 1) }}><Plus size={13}/>插入点</button><button aria-label="删除鼠标关键点" disabled={endpoint} onClick={() => { onChange(action.points.filter((_, i) => i !== current)); setIndex(current - 1) }}><Minus size={13}/>删除点</button></div>
    </details>
    <button className="text-button" aria-label="重新录制鼠标操作" onClick={onRecord}><RotateCcw size={14}/>重新录制这段操作</button>
    <p className="library-footnote">框选从空白桌面开始。正式演出会真实点击；右键菜单遮挡后续目标时会停止。</p>
  </>
}
