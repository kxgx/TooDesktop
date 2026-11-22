import type { DesktopAction, DesktopLayout, EventDraft, EventTrack } from '../contracts/index.ts'
import { actionSpan, createIconScenePlayer, selectedIcons, sortedActions } from './animation.ts'

export const trackGroups = {
  field: { name: '区域力场', kinds: ['force-field'] },
  mouse: { name: '鼠标操作', kinds: ['mouse-sequence'] },
  windows: { name: '桌面窗口', kinds: ['show-desktop', 'restore-windows'] },
  'this-pc': { name: '此电脑', kinds: ['window-open', 'window-close', 'window-move', 'window-minimize', 'window-maximize', 'window-restore'] },
  icons: { name: '图标显隐', kinds: ['show-icons', 'hide-icons'] },
  animation: { name: '图标效果', kinds: ['icons-fall'] }
} satisfies Record<EventTrack['group'], { name: string; kinds: string[] }>
export const groupFor = (action: DesktopAction) => (Object.keys(trackGroups) as EventTrack['group'][]).find(key => (trackGroups[key].kinds as string[]).includes(action.kind))!
export function overlaps(a: DesktopAction, b: DesktopAction, desktop?: DesktopLayout) {
  return a.atMs < b.atMs + Math.max(1, actionSpan(b, desktop)) && b.atMs < a.atMs + Math.max(1, actionSpan(a, desktop))
}
export function placeAction(draft: EventDraft, action: DesktopAction, desktop?: DesktopLayout, preferred?: string, forceNew = false): EventDraft {
  const tracks = [...(draft.tracks || [])], group = groupFor(action)
  const free = (track: EventTrack) => track.group === group && !track.locked && !draft.actions.some(other => other.id !== action.id && other.trackId === track.id && overlaps(action, other, desktop))
  let track = forceNew ? undefined : tracks.find(t => t.id === preferred && free(t)) || tracks.find(free)
  if (!track) {
    const number = tracks.filter(t => t.group === group).length + 1
    track = { id: crypto.randomUUID(), group, name: `${trackGroups[group].name} ${number}`, locked: false }
    tracks.push(track)
  }
  const placed = { ...action, trackId: track.id }
  return { ...draft, tracks, actions: draft.actions.some(a => a.id === action.id) ? draft.actions.map(a => a.id === action.id ? placed : a) : [...draft.actions, placed] }
}
// Old drafts are allocated once on opening. Subsequent time edits never repack lanes.
export function normalizeTimeline(draft: EventDraft, desktop?: DesktopLayout): EventDraft {
  const ids = new Set<string>()
  const tracks = (draft.tracks || []).filter(track => { if (ids.has(track.id)) return false; ids.add(track.id); return true })
  let result = { ...draft, tracks, actions: [] as DesktopAction[] }
  for (const action of sortedActions(draft.actions)) {
    if (tracks.some(t => t.id === action.trackId && t.group === groupFor(action))) result.actions.push(action)
    else result = placeAction(result, action, desktop) as typeof result
  }
  // Preserve ordering of simultaneous events, independently of track order.
  return { ...result, actions: draft.actions.map(action => result.actions.find(a => a.id === action.id)!) }
}
export function snapTime(value: number, edges: number[], threshold: number) {
  let distance = threshold, target: number | undefined
  for (const edge of edges) if (Math.abs(edge - value) <= distance) { distance = Math.abs(edge - value); target = edge }
  return { value: Math.round(target ?? value), target }
}
// Reference the scene immediately before this event, including earlier events
// at the same timestamp. Selection uses moved entities, never original positions.
export function actionCandidates(actions: DesktopAction[], action: DesktopAction, desktop: DesktopLayout) {
  if (action.kind !== 'icons-fall') return []
  const ordered = sortedActions(actions), before = ordered.slice(0, ordered.findIndex(a => a.id === action.id))
  const scene = createIconScenePlayer(before, desktop).evaluate(action.atMs)
  const available = desktop.icons.flatMap((icon, index) => {
    const pose = scene.icons[index]
    return pose.opacity > .001 ? [{ ...icon, x: icon.x + pose.x, y: icon.y + pose.y }] : []
  })
  return selectedIcons(action, { ...desktop, icons: available })
}
