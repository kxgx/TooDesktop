import { useState } from 'react'
import { Plus, Server, Globe, Trash2, Check } from 'lucide-react'
import type { Command, LocalAIStatus } from '../../../../packages/contracts/index.ts'
import type { ModelProfile, ModelProfileInput } from '../../../../packages/contracts/models.ts'
import { MAX_MODEL_CONTEXT, MAX_MODEL_OUTPUT } from '../../../../packages/contracts/model-budget.ts'
import { Modal } from './ui/dialog.tsx'
import { Select } from './ui/select.tsx'
import './assistant-model-settings.css'
import { LocalAISettings } from './generation-runtime.tsx'

const blank = (): ModelProfileInput => ({ name: '', protocol: 'ollama', location: 'local', baseUrl: 'http://127.0.0.1:11434', model: '', vision: true, tools: true, contextWindow: 131072, maxTokens: 16384 })
export function AssistantModelSettings({ profiles, localAI, locked, request, close, report, embedded = false }: { embedded?: boolean; localAI?: LocalAIStatus; profiles: ModelProfile[]; locked: boolean; request(command: Command): Promise<unknown>; close(): void; report(error: string): void }) {
  const [selectedId, setSelectedId] = useState(profiles.find(profile => profile.protocol === 'managed')?.id)
  const managed = profiles.find(profile => profile.id === selectedId && profile.protocol === 'managed')
  const [form, setForm] = useState<ModelProfileInput>(blank), [key, setKey] = useState(''), [clearKey, setClearKey] = useState(false), [hasKey, setHasKey] = useState(false), [busy, setBusy] = useState(false), [notice, setNotice] = useState('')
  function select(profile?: ModelProfile) {
    setSelectedId(profile?.id); setNotice(''); setKey(''); setClearKey(false)
    if (profile?.protocol === 'managed') return
    setForm(profile ? { id: profile.id, revision: profile.revision, name: profile.name, protocol: profile.protocol as ModelProfileInput['protocol'], location: profile.location, baseUrl: profile.baseUrl, model: profile.model, vision: profile.vision, tools: profile.tools, contextWindow: profile.contextWindow, maxTokens: profile.maxTokens } : blank())
    setKey(''); setClearKey(false); setHasKey(!!profile?.hasKey); setNotice('')
  }
  async function action(kind: 'save' | 'test' | 'remove') {
    setBusy(true); setNotice('')
    try {
      if (kind === 'save') {
        const saved = await request({ type: 'assistant.model.save', profile: form, ...(key || clearKey ? { apiKey: key } : {}) }) as ModelProfile
        select(saved); setNotice('已保存，可在输入框的模型菜单中选择。')
      } else if (kind === 'test' && form.id) {
        const result = await request({ type: 'assistant.model.test', id: form.id }) as { detail: string; models: string[] }; setNotice(result.detail)
      } else if (kind === 'remove' && form.id) { await request({ type: 'assistant.model.remove', id: form.id }); select(); setNotice('已删除模型配置。') }
    } catch (cause) { report(cause instanceof Error ? cause.message : '模型设置未完成') }
    finally { setBusy(false) }
  }
  const edit = <K extends keyof ModelProfileInput>(field: K, value: ModelProfileInput[K]) => setForm(current => ({ ...current, [field]: value }))
  const body = <div className="assistant-model-settings">
    <nav aria-label="已配置模型"><button onClick={() => select()} disabled={busy}><Plus size={14}/>添加模型</button>{profiles.map(profile => <button key={profile.id} className={selectedId === profile.id ? 'selected' : ''} onClick={() => select(profile)} disabled={busy}>{profile.location === 'remote' ? <Globe size={14}/> : <Server size={14}/>}<span>{profile.name}<small>{profile.protocol === 'managed' ? '应用内置' : profile.location === 'remote' ? '远程接口' : '本机接口'}</small></span></button>)}</nav>
    {managed ? <section className="assistant-managed-model"><Server size={28}/><h2>{managed.name}</h2><p>由 TooDesktop 管理的本地模型。</p><LocalAISettings key={managed.id} status={managed.status || (managed.id === 'managed-qwen' ? localAI : undefined)} modelId={managed.id as 'managed-qwen' | 'managed-flash-next' | 'managed-qwen-iq4'} request={request}/><dl><dt>运行位置</dt><dd>本机推理</dd><dt>模型</dt><dd>{managed.model}</dd><dt>图片理解</dt><dd>{managed.vision ? '支持' : '未启用'}</dd><dt>工具调用</dt><dd>{managed.tools ? '支持' : '未启用'}</dd><dt>上下文窗口</dt><dd>{managed.contextWindow.toLocaleString()}</dd></dl><p>其他本地模型或远程服务，可通过“添加模型”连接。</p></section> : <form onSubmit={event => { event.preventDefault(); void action('save') }}>
      <div className="assistant-model-form-body"><h3>{form.id ? form.name : "添加模型连接"}</h3><div className="assistant-model-fields">
        <label className="wide">显示名称<input aria-label="模型显示名称" required maxLength={60} value={form.name} onChange={event => edit('name', event.target.value)} placeholder="例如：我的视觉模型"/></label>
        <label>运行位置<Select aria-label="模型运行位置" value={form.location} onChange={event => edit('location', event.target.value as 'local' | 'remote')}><option value="local">本机接口</option><option value="remote">远程接口</option></Select></label>
        <label>接口协议<Select aria-label="模型接口协议" value={form.protocol} onChange={event => { const protocol = event.target.value as ModelProfileInput['protocol']; setForm(current => ({ ...current, protocol, baseUrl: !current.id && current.location === 'local' ? protocol === 'ollama' ? 'http://127.0.0.1:11434' : 'http://127.0.0.1:1234/v1' : current.baseUrl })) }}><option value="ollama">Ollama</option><option value="openai-compatible">OpenAI 兼容</option></Select></label>
        <label className="wide">接口地址<input aria-label="模型接口地址" required value={form.baseUrl} onChange={event => edit('baseUrl', event.target.value)} placeholder={form.protocol === 'ollama' ? 'http://127.0.0.1:11434' : 'https://服务地址/v1'}/><small>{form.protocol === 'ollama' ? '填写服务根地址，应用会调用 /api/chat。' : '填写包含 /v1 的基础地址，不包含 /chat/completions。'}</small></label>
        <label className="wide">模型 ID<input aria-label="模型ID" required maxLength={160} value={form.model} onChange={event => edit('model', event.target.value)} placeholder="服务中实际的模型名称"/></label>
        <label className="wide">API 密钥<input aria-label="模型API密钥" type="password" autoComplete="off" value={key} maxLength={2000} onChange={event => { setKey(event.target.value); setClearKey(false) }} placeholder={hasKey ? '已保存，留空保持现有密钥' : '本机服务通常可留空'}/>{hasKey && <span className="assistant-key-state"><Check size={12}/>已加密保存<button type="button" className="text-button" onClick={() => { setKey(''); setClearKey(true) }}>{clearKey ? '保存时将清除' : '清除密钥'}</button></span>}</label>
        <div className="wide assistant-model-capabilities"><label><input type="checkbox" checked={form.vision} onChange={event => edit('vision', event.target.checked)}/>支持看图</label><label><input type="checkbox" checked={form.tools} onChange={event => edit('tools', event.target.checked)}/>支持工具调用</label></div>
        <details className="wide"><summary>高级参数</summary><div className="assistant-model-advanced"><label>上下文容量<input aria-label="模型上下文容量" type="number" min={8192} max={MAX_MODEL_CONTEXT} required value={form.contextWindow} onChange={event => edit('contextWindow', Number(event.target.value))}/></label><label>单次最大输出<input aria-label="模型最大输出" type="number" min={256} max={MAX_MODEL_OUTPUT} required value={form.maxTokens} onChange={event => edit('maxTokens', Number(event.target.value))}/></label></div></details>
      </div>
      <p className="assistant-model-note">{form.location === 'remote' ? '选择远程模型发送后，会话上下文、所附图片和工具结果将发送到此服务。不会自动改用其他模型。' : '本机服务由你启动和管理；地址在本机不代表服务不会转发，请使用实际在本机运行的模型。'} 密钥由当前Windows账户加密，换电脑后需重新填写。</p>
      </div>
      {notice && <p className="assistant-model-notice" role="status">{notice}</p>}
      {locked && <p className="assistant-model-note">现有任务、提问或队列处理完后，可以保存或删除配置。</p>}
      <footer><button type="button" className="text-button" disabled={!form.id || busy || locked} onClick={() => void action('remove')}><Trash2 size={14}/>删除</button><button type="button" disabled={!form.id || busy} onClick={() => void action('test')}>测试已保存连接</button><button className="primary" disabled={busy || locked}>保存模型</button></footer>
    </form>}
  </div>
  return embedded ? <><h2>模型与连接</h2><p className="assistant-setting-intro">选择已有连接查看详情，或添加自己的模型服务。</p>{body}</> : <Modal title="模型管理" className="assistant-model-modal" onClose={close}>{body}</Modal>
}
