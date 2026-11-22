import { useState } from 'react'
import { AlertTriangle, Copy } from 'lucide-react'
import type { Command, GenerationAttention } from '../../../../../packages/contracts/index.ts'

export function GenerationAttentionNotice({ attention, projectName, request, copyDiagnostics }: { attention: GenerationAttention; projectName: string; request(command: Command): Promise<unknown>; copyDiagnostics(): Promise<void> }) {
  const [pending, setPending] = useState(false)
  const minutes = Math.max(1, Math.floor((Date.parse(attention.detectedAt) - Date.parse(attention.lastActivityAt)) / 60000))
  const act = async (cancel: boolean) => {
    setPending(true)
    try { await request(cancel ? { type: 'generation.cancel', jobId: attention.jobId } : { type: 'generation.continue-waiting', jobId: attention.jobId, detectedAt: attention.detectedAt }) }
    catch { /* The shared request handler records and displays the error. */ }
    finally { setPending(false) }
  }
  return <aside className="generation-attention" aria-label="生成任务需要确认">
    <div role="alert"><strong><AlertTriangle size={16}/>{attention.reason === 'status-unavailable' ? '暂时无法确认生成状态' : '生成任务可能卡住'}</strong><p>{projectName} · {attention.stage}</p><p>{attention.reason === 'status-unavailable' ? '连续多次无法读取引擎状态，但进程仍在运行。你可以继续等待或取消。' : `已 ${minutes} 分钟没有新的计算进展。任务可能仍在处理较长步骤，你可以继续等待或取消。`}</p></div>
    <div className="generation-attention-actions"><button className="primary" disabled={pending} onClick={() => void act(false)}>继续等待</button><button disabled={pending} onClick={() => void act(true)}>取消任务</button><button className="text-button" onClick={() => void copyDiagnostics()}><Copy size={13}/>复制诊断</button></div>
    <small>继续等待后，10 分钟内不重复提醒；{attention.reason === 'status-unavailable' ? '状态查询' : '计算进展'}恢复时提示自动消失。</small>
  </aside>
}
