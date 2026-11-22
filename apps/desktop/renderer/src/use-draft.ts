import { useEffect, useRef, useState } from 'react'
import type { EventDraft } from '../../../../packages/contracts/index.ts'

// Keep writes in order so a slow autosave cannot overwrite a newer draft.
export function useDraftSave(spec: EventDraft) {
  const latest = useRef(spec), persisted = useRef<string | undefined>(undefined), mounted = useRef(true)
  const queue = useRef<Promise<void>>(Promise.resolve()), timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const [status, setStatus] = useState('草稿'), [error, setError] = useState('')
  latest.current = spec
  function flush() {
    clearTimeout(timer.current)
    const value = structuredClone(latest.current), key = JSON.stringify(value)
    const write = queue.current.catch(() => {}).then(async () => {
      if (key === persisted.current) return
      if (mounted.current) { setStatus('保存中…'); setError('') }
      const reply = await window.too.request({ type: 'draft.save', spec: value })
      if (!reply.ok) throw new Error(reply.error)
      persisted.current = key
      if (mounted.current) setStatus(JSON.stringify(latest.current) === key ? '已自动保存' : '等待保存…')
    }).catch(error => {
      if (mounted.current) { setStatus('保存失败'); setError(error instanceof Error ? error.message : String(error)) }
      throw error
    })
    queue.current = write
    return write
  }
  useEffect(() => {
    if (JSON.stringify(spec) === persisted.current) return
    setStatus('等待保存…')
    timer.current = setTimeout(() => { void flush().catch(() => {}) }, 650)
    return () => clearTimeout(timer.current)
  }, [spec])
  useEffect(() => () => { mounted.current = false; clearTimeout(timer.current); void flush().catch(() => {}) }, [])
  return { status, error, flush }
}
