import { FileText, FolderOpen, ArrowUpRight, CircleHelp, X, ChevronLeft, ChevronRight, Paperclip, Files, Search } from 'lucide-react'
import { useState } from 'react'
import type { AssistantFile, AssistantQuestion } from '../../../../packages/contracts/assistant.ts'
import { AssistantMarkdown } from './ui/assistant-markdown.tsx'
import './assistant-task-ui.css'

export type DocumentPreview = { file: AssistantFile; text: string; page: number; offset: number; totalCharacters: number; nextOffset: number | null; imageDataUrl?: string }
export function FileRows({ files, open }: { files: AssistantFile[]; open(file: AssistantFile, action: 'preview' | 'reveal' | 'run'): void }) {
  return <div className="assistant-file-list">{files.map(file => <div className="assistant-file-row" key={file.id}>
    <span className="assistant-file-symbol">{file.image ? <img src={file.image.thumbnail} alt=""/> : <FileText size={21}/>}</span>
    <button className="assistant-file-name" onClick={() => open(file, 'preview')}><strong>{file.name}</strong><small>{file.kind === 'input' ? '参考资料' : `成果 · 版本 ${file.revision}`} · {file.pages > 1 ? `${file.pages} 页 · ` : ''}{Math.max(1, Math.ceil(file.bytes / 1024))} KB</small></button>
    {/\.html?$/i.test(file.name) && <button className="text-button" aria-label={`运行网页 ${file.name}`} onClick={() => open(file, 'run')}>运行网页<ArrowUpRight size={13}/></button>}
    <button className="text-button assistant-file-open" aria-label={`打开文件 ${file.name}`} onClick={() => open(file, 'preview')}>打开<ArrowUpRight size={13}/></button>
    <button className="icon-button" aria-label={`定位文件 ${file.name}`} title="在文件夹中显示" onClick={() => open(file, 'reveal')}><FolderOpen size={15}/></button>
  </div>)}</div>
}

/** Choices and free text share the workspace composer; there is only one answer field. */
export function QuestionPrompt({ question, answer, disabled, select }: { question: AssistantQuestion; answer: string; disabled: boolean; select(answer: string): void }) {
  return <section className="assistant-question" aria-label="需要你的回答"><header><CircleHelp size={15}/><span>需要你确认一个问题</span></header><h3>{question.question}</h3>
    {!!question.options.length && <div className="assistant-question-options">{question.options.map((option, index) => <button key={option} className={answer === option ? 'selected' : ''} aria-label={option} aria-pressed={answer === option} disabled={disabled} onClick={() => select(option)}><span>{index + 1}</span>{option}</button>)}</div>}
  </section>
}

export function WorkFilesPanel({ files, tabs, preview, pending, busy, close, select, closeTab, open, add, folder, browse, load }: {
  files: AssistantFile[]; tabs: AssistantFile[]; preview?: DocumentPreview; pending?: string; busy: boolean;
  close(): void; select(file?: AssistantFile): void; closeTab(id: string): void; open(file: AssistantFile, action: 'preview' | 'reveal' | 'run'): void;
  add(): void; folder(): void; browse(): void; load(page: number, offset: number): void;
}) {
  const outputs = files.filter(file => file.kind === 'output'), inputs = files.filter(file => file.kind === 'input')
  const latest = outputs.filter(file => !outputs.some(other => other.name === file.name && other.revision > file.revision))
  const [filter,setFilter]=useState<'all'|'output'|'input'>('all'),[search,setSearch]=useState('')
  const visible=[...latest,...inputs].filter(file=>(filter==='all'||file.kind===filter)&&file.name.toLowerCase().includes(search.trim().toLowerCase()))
  const hasPages = preview && (preview.file.pages > 1 || preview.offset > 0 || preview.nextOffset !== null)
  return <aside className="assistant-files-panel" aria-label="工作文件面板">
    <header className="assistant-files-heading"><FolderOpen size={16}/><strong>工作文件</strong><span>{files.length}</span><button className="icon-button" aria-label="关闭工作文件" title="关闭工作文件" onClick={close}><X size={17}/></button></header>
    {!!tabs.length&&<div className="assistant-file-tabs" aria-label="已打开的文件"><button className={!preview && !pending ? 'selected' : ''} onClick={() => select()}><Files size={14}/>全部文件</button>{tabs.map(file => <div className={file.id === (pending || preview?.file.id) ? 'selected' : ''} key={file.id}><button title={`${file.name} · 版本 ${file.revision}`} aria-label={`查看文件标签 ${file.name} 版本 ${file.revision}`} onClick={() => select(file)}>{file.name}</button><button className="icon-button" aria-label={`关闭文件标签 ${file.name} 版本 ${file.revision}`} onClick={() => closeTab(file.id)}><X size={12}/></button></div>)}</div>}
    {pending ? <div className="assistant-file-loading" role="status">正在打开文件…</div> : preview ? <>
      <div className="assistant-document-heading"><FileText size={18}/><div><strong>{preview.file.name}</strong><span>{preview.file.kind === 'output' ? `成果 · 版本 ${preview.file.revision}` : '参考资料'} · 只读预览</span></div><button className="icon-button" aria-label={`定位文件 ${preview.file.name}`} title="在文件夹中显示" onClick={() => open(preview.file, 'reveal')}><FolderOpen size={16}/></button></div>
      {preview.imageDataUrl ? <div className="assistant-document-image"><img src={preview.imageDataUrl} alt={preview.file.name}/></div> : <div className="assistant-document-content assistant-message-text formatted" key={`${preview.file.id}:${preview.page}:${preview.offset}`}>{preview.file.name.toLowerCase().endsWith('.md') ? <AssistantMarkdown>{preview.text}</AssistantMarkdown> : <pre>{preview.text}</pre>}</div>}
      <footer className="assistant-document-footer">{hasPages && <div className="assistant-document-pagination"><button aria-label="上一段" disabled={preview.page === 1 && preview.offset === 0} onClick={() => load(preview.offset ? preview.page : preview.page - 1, Math.max(0, preview.offset - 100000))}><ChevronLeft size={14}/>上一段</button><span>第 {preview.page} / {preview.file.pages} 页</span><button aria-label="下一段" disabled={preview.nextOffset === null && preview.page === preview.file.pages} onClick={() => load(preview.nextOffset !== null ? preview.page : preview.page + 1, preview.nextOffset || 0)}>下一段<ChevronRight size={14}/></button></div>}<p>{preview.imageDataUrl ? '模型查看最长边 1600 像素以内的副本，原文件会保留。' : preview.file.name.toLowerCase().endsWith('.pdf') ? 'PDF 提取文字 · 原版排版和图表请查看原文件' : '继续对话即可让图零零修改，旧版本会保留。'}</p></footer>
    </> : <>
      <div className="assistant-files-actions"><button className="text-button" onClick={browse}><FolderOpen size={14}/>浏览目录<ChevronRight size={13}/></button><div><button className="text-button" onClick={add} disabled={busy}><Paperclip size={14}/>添加资料</button><button className="icon-button" aria-label="打开目录" title="在资源管理器中打开目录" onClick={folder}><ArrowUpRight size={15}/></button></div></div>
      {!!files.length&&<div className="assistant-files-filter"><div aria-label="文件类型筛选">{([['all','全部'],['output','成果'],['input','资料']] as const).map(([value,label])=><button key={value} aria-pressed={filter===value} onClick={()=>setFilter(value)}>{label}<span>{value==='all'?latest.length+inputs.length:value==='output'?latest.length:inputs.length}</span></button>)}</div><label><Search size={13}/><input aria-label="搜索会话文件" placeholder="搜索文件" value={search} onChange={e=>setSearch(e.target.value)}/></label></div>}
      <div className={`assistant-files-scroll ${!files.length?'is-empty':''}`}>{!files.length?<div className="assistant-files-empty"><Files size={30}/><h3>此会话还没有文件</h3><p>添加参考资料，或让图零零创建文件。</p><button onClick={add} disabled={busy}><Paperclip size={14}/>添加资料</button><button className="text-button" onClick={browse}>查看工作目录<ArrowUpRight size={13}/></button></div>:<>{visible.length?<FileRows files={visible} open={open}/>:<p className="assistant-files-note">没有匹配的文件。</p>}{!search&&filter!=='input'&&outputs.length>latest.length&&<details className="assistant-file-versions"><summary>历史版本 · {outputs.length-latest.length}</summary><FileRows files={outputs.filter(file=>!latest.includes(file))} open={open}/></details>}</>}</div>
      <footer className="assistant-document-footer"><p>{latest.length+inputs.length} 个文件 · 保存在当前会话目录</p></footer>
    </>}
  </aside>
}
