/**
 * 设置 → 对话与语音 → 麦克风 / 扬声器 store devices by their Windows name: the voice engine (NAudio) and every page
 * (Chromium, whose device ids differ per page) can both find the same device by it. Empty = the system default.
 */
export async function audioDeviceId(kind: 'audioinput' | 'audiooutput', name: string) {
  if (!name) return ''
  try {
    const devices = (await navigator.mediaDevices.enumerateDevices()).filter(d => d.kind === kind && d.deviceId !== 'default' && d.deviceId !== 'communications')
    return (devices.find(d => d.label === name) ?? devices.find(d => d.label.includes(name) || (d.label && name.includes(d.label))))?.deviceId ?? ''
  } catch { return '' }
}
/** The speakers Windows has (names), for the settings list. */
export async function speakerNames() {
  try { return [...new Set((await navigator.mediaDevices.enumerateDevices()).filter(d => d.kind === 'audiooutput' && d.deviceId !== 'default' && d.deviceId !== 'communications' && d.label).map(d => d.label))] } catch { return [] }
}
/** Send this audio element / context to the chosen speaker (the default when it is gone). */
export async function useSpeaker(target: HTMLMediaElement | AudioContext, name: string) {
  const sink = target as unknown as { setSinkId?(id: string): Promise<void> }
  if (!sink.setSinkId) return
  await sink.setSinkId(await audioDeviceId('audiooutput', name)).catch(() => sink.setSinkId!('').catch(() => {}))
}
