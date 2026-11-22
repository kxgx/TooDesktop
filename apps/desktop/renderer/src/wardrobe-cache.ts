/** Ownership, cancellation and disposal for the small set of nearby GPU assets. */
export class WardrobeCache<T> {
  private entries = new Map<string, { abort: AbortController; promise: Promise<T>; value?: T }>()
  private retained = new Set<string>()
  private closed = false
  constructor(private load: (id: string, signal: AbortSignal) => Promise<T>, private release: (value: T) => void) {}
  retain(ids: readonly string[]) {
    this.retained = new Set(ids)
    for (const [id, entry] of this.entries) if (!this.retained.has(id)) {
      this.entries.delete(id); entry.abort.abort()
      if (entry.value) this.release(entry.value)
    }
  }
  get size() { return this.entries.size }
  peek(id: string) { return this.entries.get(id)?.value }
  ensure(id: string): Promise<T> {
    if (this.closed || !this.retained.has(id)) return Promise.reject(new DOMException('Asset no longer retained', 'AbortError'))
    const prior = this.entries.get(id)
    if (prior) return prior.promise
    const abort = new AbortController()
    const entry = { abort, promise: undefined as unknown as Promise<T>, value: undefined as T | undefined }
    entry.promise = Promise.resolve().then(() => {
      if (abort.signal.aborted) throw new DOMException('Asset load superseded', 'AbortError')
      return this.load(id, abort.signal)
    }).then(value => {
      if (this.closed || abort.signal.aborted || this.entries.get(id) !== entry) {
        this.release(value); throw new DOMException('Asset load superseded', 'AbortError')
      }
      entry.value = value; return value
    }).catch(error => { abort.abort(); if (this.entries.get(id) === entry) this.entries.delete(id); throw error })
    this.entries.set(id, entry)
    return entry.promise
  }
  dispose() { this.closed = true; this.retain([]) }
}
