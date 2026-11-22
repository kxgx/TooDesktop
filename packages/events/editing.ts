import { mouseSequenceIssues } from '../contracts/mouse.ts'
import { windowTimelineIssues } from '../contracts/index.ts'
import type { DesktopAction, DesktopLayout, EventDraft, FallAction } from '../contracts/index.ts'
import { actionSpan, createAction, selectedIcons, sortedActions } from './animation.ts'

export const actionHelp: Record<DesktopAction['kind'], string> = {
  'force-field': '在区域内持续施力；进入范围的图标会受影响，离开或结束后保持惯性。',
  'mouse-sequence': '按轨迹移动、点击或框选。直接调整目标和关键点，也可以在预览里录制。',
  'window-open': '打开本次演出专用的此电脑窗口；需要关闭时添加关闭动作。',
  'window-close': '关闭本次演出的此电脑，不影响原有文件夹。',
  'window-move': '把此电脑窗口移动并缩放到目标范围，可调整持续时间与缓动。',
  'window-minimize': '把本次演出的此电脑收进任务栏。',
  'window-maximize': '把本次演出的此电脑最大化到主屏工作区。',
  'window-restore': '从最大化或最小化还原到此前的位置和尺寸。',
  'show-desktop': '收起应用窗口，让桌面上的视频露出来。',
  'restore-windows': '把收起的应用窗口恢复到演出前的状态。',
  'hide-icons': '图标立即消失，不包含掉落动画。',
  'show-icons': '让桌面图标回到原来的位置。',
  'icons-fall': '让选中的图标按预设获得初始动量，并在重力、阻力和碰撞作用下运动。'
}
const timelineGroups = [
  { id:'field',label:'区域力场',prefix:'F',kinds:['force-field'] as DesktopAction['kind'][] },
  { id: 'mouse', label: '鼠标操作', prefix: 'M', kinds: ['mouse-sequence'] as DesktopAction['kind'][] },
  { id: 'windows', label: '窗口', prefix: 'W', kinds: ['show-desktop', 'restore-windows'] as DesktopAction['kind'][] },
  { id: 'this-pc', label: '此电脑', prefix: 'PC', kinds: ['window-open', 'window-close', 'window-move', 'window-minimize', 'window-maximize', 'window-restore'] as DesktopAction['kind'][] },
  { id: 'icons', label: '图标显隐', prefix: 'I', kinds: ['hide-icons', 'show-icons'] as DesktopAction['kind'][] },
  { id: 'animation', label: '图标动画', prefix: 'A', kinds: ['icons-fall'] as DesktopAction['kind'][] }
]
export type TimelineRow = { id: string; group: string; label: string; kinds: DesktopAction['kind'][]; actions: DesktopAction[] }
export function timelineRows(actions: DesktopAction[], desktop?: DesktopLayout): TimelineRow[] {
  return timelineGroups.flatMap(group => {
    const lanes: { end: number; actions: DesktopAction[] }[] = []
    for (const action of sortedActions(actions).filter(item => group.kinds.includes(item.kind))) {
      const end = action.atMs + Math.max(240, actionSpan(action, desktop))
      const lane = lanes.find(item => item.end <= action.atMs)
      if (lane) { lane.actions.push(action); lane.end = end }
      else lanes.push({ end, actions: [action] })
    }
    if (!lanes.length) lanes.push({ end: 0, actions: [] })
    return lanes.map((lane, index) => ({ id: `${group.id}-${index + 1}`, group: group.id, label: `${group.label} ${group.prefix}${index + 1}`, kinds: group.kinds, actions: lane.actions }))
  })
}
export function starterActions(durationMs: number, desktop?: DesktopLayout): DesktopAction[] {
  const start = Math.round(Math.min(800, durationMs * .15)), single = Math.max(200, Math.round(Math.min(1200, durationMs * .32)))
  const fall = createAction('icons-fall', start) as FallAction
  fall.durationMs = single; fall.style = 'tumble'
  const count = desktop?.icons.length || 9
  fall.staggerMs = Math.max(0, Math.min(100, Math.floor((durationMs * .8 - start - single) / Math.max(1, count - 1))))
  return [createAction('show-desktop', 0), createAction('show-icons', 0), fall, createAction('show-icons', Math.round(durationMs * .86)), createAction('restore-windows', Math.round(durationMs * .94))]
}
export function fitNewAction(kind: DesktopAction['kind'], cursor: number, duration: number, desktop?: DesktopLayout): DesktopAction {
  const atMs = Math.round(cursor), remaining = duration - atMs
  if (atMs < 0 || remaining < (kind === 'force-field' || kind === 'icons-fall' || kind === 'window-move' || kind === 'mouse-sequence' ? 200 : 1)) throw new Error('此处没有足够时间，请把播放头放在片尾之前。')
  const action = createAction(kind, atMs)
  if (action.kind === 'icons-fall') {
    action.durationMs = Math.min(action.durationMs, Math.max(200, remaining))
    const count = desktop ? selectedIcons(action, desktop).length : 9
    action.staggerMs = Math.max(0, Math.min(action.staggerMs, Math.floor((remaining - action.durationMs) / Math.max(1, count - 1))))
  }
  if (action.kind === 'mouse-sequence') { action.durationMs = Math.min(action.durationMs, remaining); action.points[1].ms = action.durationMs }
  if (action.kind === 'window-move' || action.kind === 'force-field') action.durationMs = Math.min(action.durationMs, Math.max(200, remaining))
  return action
}
export function sequenceIssues(spec: EventDraft, desktop?: DesktopLayout): string[] {
  const issues: string[] = [...windowTimelineIssues(spec.actions), ...mouseSequenceIssues(spec.actions, spec.durationMs)]
  for (const action of spec.actions) {
    if (action.atMs >= spec.durationMs || action.atMs + actionSpan(action, desktop) > spec.durationMs) issues.push('有动作超出演出结束时间，请向前移动片段或缩短动画。')
  }
  let iconsVisible = desktop?.iconsVisible ?? true
  for (const action of sortedActions(spec.actions)) {
    if (action.kind === 'show-icons') iconsVisible = true
    if (action.kind === 'hide-icons') iconsVisible = false
    if (action.kind === 'icons-fall' && !iconsVisible) issues.push('掉落开始时图标已隐藏，请先添加“显示桌面图标”。')
  }
  return [...new Set(issues)]
}
