import { describe, it, expect, vi, afterEach } from 'vitest'
import { localUrl, childEnvironment, MODEL, MODEL_ENDPOINT, MODEL_CONTEXT } from '../packages/integrations/local-model'

afterEach(() => vi.unstubAllEnvs())

describe('local inference boundary', () => {
  it.each(['https://api.example.com', 'http://192.0.2.10:11434', 'http://127.0.0.1.example.com', 'file:///C:/model', 'http://user:token@localhost:11434'])('rejects nonlocal or credential-bearing endpoint %s', endpoint => {
    expect(() => localUrl(endpoint)).toThrow()
  })
  it('loads the same pinned profile used by deployment', () => {
    expect(MODEL).toBe('qwen3.8:27b')
    expect(localUrl(MODEL_ENDPOINT).hostname).toBe('127.0.0.1')
    expect(MODEL_CONTEXT).toBe(131072)
  })
  it('does not inherit hosted-provider credentials into managed runtimes', () => {
    vi.stubEnv('OPENAI_API_KEY', 'unit-test-not-a-key')
    vi.stubEnv('ANTHROPIC_API_KEY', 'unit-test-not-a-key')
    vi.stubEnv('OLLAMA_API_KEY', 'unit-test-not-a-key')
    vi.stubEnv('HTTPS_PROXY', 'http://127.0.0.1:7890')
    const env = childEnvironment()
    expect(env.OPENAI_API_KEY).toBeUndefined()
    expect(env.ANTHROPIC_API_KEY).toBeUndefined()
    expect(env.OLLAMA_API_KEY).toBeUndefined()
    expect(env.HTTPS_PROXY).toBe('http://127.0.0.1:7890')
    expect(env.NO_PROXY).toContain('127.0.0.1')
  })
})

