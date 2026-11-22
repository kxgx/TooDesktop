import { useEffect, useRef, useSyncExternalStore } from 'react'
import type { TulingState } from '../../../../packages/contracts/tuling.ts'
import { useSpeaker } from './audio-devices.ts'

// The sentence she is saying right now, for subtitles (the chat page reads it; the player writes it).
let speakingText = '', speakingLine: { id: string; clipId?: string } | undefined
const listeners = new Set<() => void>()
function setSpeaking(text: string, line?: { id: string; clipId?: string }) { if (text === speakingText && line?.id === speakingLine?.id) return; speakingText = text; speakingLine = line; for (const l of listeners) l() }
const subscribe = (cb: () => void) => { listeners.add(cb); return () => { listeners.delete(cb) } }
export function useTulingSpeaking() { return useSyncExternalStore(subscribe, () => speakingText) }
/** The line playing right now, with the expression video it carries (the stage plays it). */
export function useTulingSpeakingLine() { return useSyncExternalStore(subscribe, () => speakingLine) }

/**
 * Plays 图零零's queued sentences in order and reports each one back, from the app shell — so she keeps talking
 * (and the microphone resumes afterwards) whichever page is open, not only while the chat page is mounted.
 */
export function TulingVoicePlayer() {
  const audio = useRef<HTMLAudioElement | undefined>(undefined)
  const current = useRef<string | undefined>(undefined)
  const speech = useRef<TulingState['speech']>([]), speaker = useRef('')
  useEffect(() => {
    const play = (queue: TulingState['speech']) => {
      speech.current = queue
      if (current.current && !queue.some(s => s.id === current.current)) { audio.current?.pause(); current.current = undefined; setSpeaking('') }
      if (current.current || !queue.length) return
      const item = queue[0]
      current.current = item.id; setSpeaking(item.text, { id: item.id, ...(item.clipId ? { clipId: item.clipId } : {}) })
      const element = audio.current ??= new Audio()
      const finish = () => {
        if (current.current !== item.id) return
        current.current = undefined; setSpeaking('')
        void window.too.tuling({ type: 'played', id: item.id }).then(r => { if (r.ok) play(r.state.speech) })
      }
      element.onended = finish
      element.onerror = () => { console.error('图零零语音播放失败：' + (element.error?.message || element.error?.code || '未知')); finish() }
      element.src = item.url
      void useSpeaker(element, speaker.current).then(() => element.play()).catch(error => {
        // Interrupted on purpose (a new message, 打断): the line was already let go, nothing failed.
        if (error instanceof DOMException && error.name === 'AbortError') return
        console.error('图零零语音播放失败：' + String(error)); finish()
      })
    }
    void window.too.tuling({ type: 'state' }).then(r => { if (r.ok) { speaker.current = r.state.settings.speaker; play(r.state.speech) } })
    const off = window.too.subscribe(event => { if (event.type === 'tuling') { speaker.current = event.state.settings.speaker; play(event.state.speech) } })
    return () => { off(); audio.current?.pause(); setSpeaking('') }
  }, [])
  return null
}
