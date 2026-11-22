import type { GenerationAttention } from '../contracts/index.ts'

// A lack of observations is a reason to ask, not proof that GPU execution stopped.
export class GenerationActivityWatch {
  private lastActivity: number
  private remindAfter = 0
  private detailed = false
  private signature = ''
  private stage = '准备本地生成'
  private pending?: GenerationAttention
  private statusUnavailable = false
  constructor(private jobId: string, private now: () => number = Date.now) { this.lastActivity = now() }
  get attention() { return this.pending }
  observe(stage: string, signature: string, detailed = false) {
    if (!detailed && signature === this.signature) return false
    if (stage !== this.stage) this.detailed = false
    this.stage = stage; this.signature = signature; this.detailed ||= detailed
    this.lastActivity = this.now()
    if (this.statusUnavailable) return false
    this.remindAfter = 0
    const cleared = !!this.pending; this.pending = undefined
    return cleared
  }
  check() {
    const now = this.now(), thresholdMs = this.detailed ? 180_000 : 600_000
    if (this.pending || now < this.remindAfter || (!this.statusUnavailable && now - this.lastActivity < thresholdMs)) return false
    this.pending = { jobId: this.jobId, detectedAt: new Date(now).toISOString(), lastActivityAt: new Date(this.lastActivity).toISOString(), stage: this.stage, reason: this.statusUnavailable ? 'status-unavailable' : 'no-progress' }
    return true
  }
  connection(unavailable: boolean) {
    this.statusUnavailable = unavailable
    if (!unavailable && this.pending?.reason === 'status-unavailable') { this.pending = undefined; return true }
    return unavailable ? this.check() : false
  }
  continueWaiting(detectedAt: string) {
    if (this.pending?.detectedAt !== detectedAt) return false
    this.pending = undefined
    // Keep the true last activity time; acknowledge snoozes only the reminder.
    this.remindAfter = this.now() + 600_000
    return true
  }
}
