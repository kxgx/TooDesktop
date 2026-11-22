import type { ModelProfileInput } from '../contracts/models.ts'
/** Remote endpoints need HTTPS. */
export function endpointUrl(profile: Pick<ModelProfileInput, 'baseUrl' | 'location'>, path: string) {
  const url = new URL(profile.baseUrl)
  if (url.username || url.password || url.search || url.hash) throw new Error('接口地址不能包含密钥、查询参数或片段')
  const loopback = ['localhost', '127.0.0.1', '[::1]'].includes(url.hostname)
  if (profile.location === 'local' && !loopback) throw new Error('本机接口请使用 localhost 或环回地址；其他地址请选择远程接口')
  if (!['http:', 'https:'].includes(url.protocol) || (!loopback && url.protocol !== 'https:')) throw new Error('远程接口需要 HTTPS')
  return new URL(url.toString().replace(/\/$/, '') + '/' + path.replace(/^\//, ''))
}
