import { useEffect, useState, type ReactNode } from 'react'
import { Check, Copy, FileText, GitBranch, RefreshCw } from 'lucide-react'
import type { AssistantFile, AssistantMessage } from '../../../../packages/contracts/assistant.ts'
import { AssistantMarkdown } from './ui/assistant-markdown.tsx'

export function AssistantMessageView({ message, files, blocked, streaming, open, fork, report, children, retry }: {
  message: AssistantMessage; files: AssistantFile[]; blocked: boolean; streaming: boolean
  open(file: AssistantFile): void; fork(message: AssistantMessage): void; report(error: string): void; children?: ReactNode; retry?: () => void
}) {
  const [copied, setCopied] = useState(false)
  useEffect(() => { if (!copied) return; const timer = setTimeout(() => setCopied(false), 1800); return () => clearTimeout(timer) }, [copied])
  async function copy() {
    try { await navigator.clipboard.writeText(message.text); setCopied(true) }
    catch { console.error('助手回复复制失败', { stage: 'clipboard' }); report('复制回复失败，请重试或复制诊断。') }
  }
  const branchLabel = message.role === 'user' ? '编辑并创建分支' : '从这里继续分支'
  return <article className={`assistant-message ${message.role}`} aria-label={message.role === 'user' ? '你的消息' : '图零零的回复'} data-message-id={message.id}>
    <div className="assistant-message-content">
      <div className="assistant-message-body">
        {!!message.attachments?.length && <div className="assistant-attachments">{message.attachments.map(id => {
          const file = files.find(file => file.id === id)
          return <button key={id} className="assistant-attachment" disabled={!file} onClick={() => file && open(file)}>{file?.image ? <img src={file.image.thumbnail} alt=""/> : <FileText size={13}/>}<span>{file?.name || '资料不可用'}</span></button>
        })}</div>}
        <div className={`assistant-message-text ${message.role === 'assistant' ? 'formatted' : ''}`}>{message.role === 'assistant' ? <AssistantMarkdown>{message.text}</AssistantMarkdown> : message.text}</div>
      </div>
      {children}
      <div className="assistant-message-actions">
        {retry && <button className="icon-button" aria-label="重新回答" title="重新回答 · 保留已完成操作" disabled={blocked || streaming} onClick={retry}><RefreshCw size={14}/></button>}
        {message.role === 'assistant' && <button className="icon-button" aria-label={copied ? '回复已复制' : '复制回复'} title={copied ? '已复制' : '复制回复'} disabled={streaming || !message.text} onClick={() => void copy()}>{copied ? <Check size={14}/> : <Copy size={14}/>}</button>}
        <button className="icon-button" aria-label={branchLabel} title={branchLabel} disabled={blocked} onClick={() => fork(message)}><GitBranch size={14}/></button>
        <span role="status">{copied ? '已复制' : ''}</span>
      </div>
    </div>
  </article>
}
