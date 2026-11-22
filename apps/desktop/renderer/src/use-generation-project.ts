import { useEffect, useRef, useState } from 'react'
import type { GenerationProject } from '../../../../packages/contracts/index.ts'

/** Serial writes also flush before switching projects and leaving the workspace. */
export function useGenerationSave(project: GenerationProject) {
  const latest = useRef(project), persisted = useRef(''), queue = useRef(Promise.resolve()), mounted = useRef(true)
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const [status, setStatus] = useState('等待保存'), [error, setError] = useState('')
  latest.current = project
  function flush() {
    clearTimeout(timer.current)
    const value = structuredClone(latest.current), key = JSON.stringify(value)
    const write = queue.current.catch(() => {}).then(async () => {
      if (key === persisted.current) return
      if (mounted.current) { setStatus('保存中'); setError('') }
      const reply = await window.too.request({ type: 'generation.project.save', project: value })
      if (!reply.ok) throw new Error(reply.error)
      persisted.current = key
      if (mounted.current) setStatus(JSON.stringify(latest.current) === key ? '已保存' : '等待保存')
    }).catch(reason => {
      if (mounted.current) { setStatus('保存失败'); setError(reason instanceof Error ? reason.message : String(reason)) }
      throw reason
    })
    queue.current = write
    return write
  }
  useEffect(() => {
    if (JSON.stringify(project) === persisted.current) return
    setStatus('等待保存')
    timer.current = setTimeout(() => { void flush().catch(() => {}) }, 650)
    return () => clearTimeout(timer.current)
  }, [project])
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; void flush().catch(() => {}) } }, [])
  return { status, error, flush }
}
