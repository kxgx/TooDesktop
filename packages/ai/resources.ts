/** Serializes GPU inference across features. Only registered, owned runtimes may release resources. */
export class InferenceResources {
  private tail: Promise<void> = Promise.resolve()
  private owner?: string
  private releases = new Map<string, () => Promise<void>>()
  register(owner: string, release: () => Promise<void>) { this.releases.set(owner, release) }
  async run<T>(owner: string, signal: AbortSignal, work: () => Promise<T>): Promise<T> {
    const previous = this.tail
    let done!: () => void
    this.tail = new Promise<void>(resolve => { done = resolve })
    try {
      await new Promise<void>((resolve,reject)=>{
        const abort=()=>reject(signal.reason || new DOMException('已取消','AbortError'))
        if(signal.aborted)return abort()
        signal.addEventListener('abort',abort,{once:true})
        void previous.then(resolve,reject).finally(()=>signal.removeEventListener('abort',abort))
      })
      signal.throwIfAborted()
      if (this.owner && this.owner !== owner) {
        await this.releases.get(this.owner)?.()
        this.owner = undefined
      }
      signal.throwIfAborted()
      this.owner = owner
      return await work()
    } finally { void previous.finally(done) }
  }
}
