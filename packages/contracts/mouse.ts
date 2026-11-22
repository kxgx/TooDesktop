import { z } from 'zod'

// Button state, not a list of clicks: chords retain their exact edge order.
export const mousePointSchema = z.object({ ms: z.number().int().min(0), x: z.number().min(0).max(1), y: z.number().min(0).max(1), buttons: z.number().int().min(0).max(3) }).strict()
export type MousePoint = z.infer<typeof mousePointSchema>
export type MouseSequence = { kind: 'mouse-sequence'; atMs: number; durationMs: number; points: MousePoint[] }
export function mouseSequenceIssues(actions: { kind: string; atMs: number }[], durationMs: number) {
  const clips = actions.filter(a => a.kind === 'mouse-sequence') as MouseSequence[]
  const issues: string[] = []
  let end = 0, count = 0
  for (const a of [...clips].sort((a, b) => a.atMs - b.atMs)) {
    const p = a.points; count += p.length
    if (a.atMs < end) issues.push('鼠标只有一个，鼠标操作片段不能同时播放。')
    end = a.atMs + a.durationMs
    if (end > durationMs) issues.push('鼠标操作超出演出结束时间。')
    if (p.length < 2 || p[0]?.ms !== 0 || p[0]?.buttons !== 0 || p.at(-1)?.buttons !== 0 || p.at(-1)!.ms > a.durationMs || p.some((v, i) => i > 0 && v.ms < p[i - 1].ms)) issues.push('鼠标录制顺序无效，必须以松开全部按键结束。')
  }
  if (count > 4096) issues.push('鼠标轨迹过长，请减少录制片段。')
  return [...new Set(issues)]
}
