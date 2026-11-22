import { describe, expect, test } from 'vitest'
import { tulingSettingsSchema } from '../packages/contracts/tuling.ts'
import { currentWay, recommendedWay, wayPatch } from '../apps/desktop/renderer/src/tuling-setup.tsx'

const base = tulingSettingsSchema.parse({ version: 1, modelId: 'local', useWake: true, wakeWords: ['图零零'], speak: true })
const online = { mode: 'online' as const, service: 'siliconflow', baseUrl: 'https://api.siliconflow.cn/v1', model: 'm', voice: '' }
const model = { id: 'a', name: '硅基流动', baseUrl: 'https://api.siliconflow.cn/v1', model: 'deepseek', hasKey: true }

describe('first-run setup', () => {
  test('a new install has not been set up', () => expect(base.setupDone).toBe(false))
  test('在线 only when chat, recognition and voice are all online', () => {
    expect(currentWay(base)).toBe('local')
    expect(currentWay({ ...base, mode: 'online', asr: online })).toBe('local')
    expect(currentWay({ ...base, mode: 'online', asr: online, tts: online })).toBe('online')
  })
  test('本地 switches all three; 在线 only when set up before', () => {
    const was = { ...base, mode: 'online' as const, modelId: 'a', asr: online, tts: online }
    expect(wayPatch('local', was, { asr: true, tts: true }, [model])).toMatchObject({ mode: 'local', asr: { mode: 'local' }, tts: { mode: 'local' } })
    expect(wayPatch('online', base, { asr: false, tts: false }, [])).toBeUndefined()
    expect(wayPatch('online', { ...base, asr: { ...online, mode: 'local' }, tts: { ...online, mode: 'local' } }, { asr: true, tts: true }, [model]))
      .toMatchObject({ mode: 'online', modelId: 'a', asr: { mode: 'online' }, tts: { mode: 'online' } })
  })
  test('recommendation follows the local chat model and the GPU', () => {
    expect(recommendedWay({ ramGb: 16 }, true)).toBe('local')
    expect(recommendedWay({ ramGb: 16 }, false)).toBe('online')
    expect(recommendedWay({ gpu: 'RTX 4060', vramGb: 8, ramGb: 32 }, false)).toBeUndefined()
    expect(recommendedWay(undefined, false)).toBeUndefined()
  })
})
