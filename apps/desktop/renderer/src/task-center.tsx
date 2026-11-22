import { useState } from 'react'
import { ArrowRight, Copy, Film, ListChecks, Maximize2, X } from 'lucide-react'
import type { Asset, Command, Snapshot } from '../../../../packages/contracts/index.ts'
import { Drawer } from './ui/dialog.tsx'
const complete = new Set(['succeeded', 'failed', 'cancelled'])
export function TaskCenter({ snapshot, onClose, onPreview, onEdit, onCanvas, request, initialJobId }: { snapshot: Snapshot; initialJobId?: string; onClose(): void; onPreview(asset: Asset): void; onEdit(asset: Asset): void; onCanvas(): void; request(command: Command, message?: string): Promise<unknown> }) {
  // Default view: what is running or produced something; cancelled runs only under 已取消.
  const [filter, setFilter] = useState('recent')
  const [focusedJob, setFocusedJob] = useState(initialJobId)
  const jobs = snapshot.generationJobs.filter(job => (!focusedJob || job.id === focusedJob) && (filter === 'recent' ? job.state !== 'cancelled' : filter === 'active' ? !complete.has(job.state) : filter === job.state))
    .sort((a, b) => Number(complete.has(a.state)) - Number(complete.has(b.state)) || b.createdAt.localeCompare(a.createdAt))
  const run = (command: Command) => void request(command).catch(() => {})
  return <Drawer title="任务中心" onClose={onClose}><div className="studio-task-heading"><h2>生成任务</h2><small>{focusedJob ? '来自助手的任务' : 'AI 创作的视频生成'}</small></div><div className="segmented task-filters" aria-label="筛选任务">{[['recent', '最近'], ['active', '进行中'], ['succeeded', '完成'], ['failed', '失败'], ['cancelled', '已取消']].map(([id, label]) => <button key={id} aria-pressed={filter === id} onClick={() => { setFocusedJob(undefined); setFilter(id) }}>{label}</button>)}</div>
    {snapshot.h3Runtime.setup?.state === 'installing' && <article className="studio-job"><h3>本地组件安装</h3><p>{snapshot.h3Runtime.setup.stage}</p><progress max={1} value={snapshot.h3Runtime.setup.progress}/><button className="text-button" onClick={() => run({ type: 'generation.setup.cancel' })}>暂停下载</button></article>}
    {jobs.map(job => { const asset = snapshot.assets.find(item => item.id === job.outputAssetId); return <article className="studio-job" key={job.id}><header><h3>{snapshot.generationProjects.find(record => record.project.id === job.projectId)?.project.name || '生成任务'}</h3><time>{new Date(job.createdAt).toLocaleString('zh-CN', { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit' })}</time></header><p>{job.stage}</p>{job.input && (<div className="job-input-summary"><span>{job.input.variant === 'fl2va' ? '首尾帧' : '全参考'}</span><span>{job.input.durationSeconds}s</span><span>{job.input.aspectRatio}</span><span>{job.input.references.length} 个参考</span></div>)}
      {!complete.has(job.state) ? <><progress max={1} value={job.progress}/><div><span>{Math.round(job.progress * 100)}%</span><button className="text-button" disabled={job.state === 'cancelling'} onClick={() => run({ type: 'generation.cancel', jobId: job.id })}><X size={12}/>{job.state === 'cancelling' ? '正在取消' : '取消生成'}</button></div></> : job.state === 'failed' ? <><p className="error">{job.error}</p><div><button className="text-button" onClick={() => run({ type: 'app.copy-diagnostics' })}><Copy size={13}/>复制诊断</button><button onClick={onCanvas}>回到画布<ArrowRight size={13}/></button></div></> : asset ? <div><button className="text-button" onClick={() => onPreview(asset)}><img className="job-thumbnail" src={asset.thumbnail} alt=""/><Maximize2 size={13}/>查看结果</button><button className="text-button" onClick={() => onEdit(asset)}><Film size={13}/>做成演出</button></div> : <small>已取消</small>}
    </article> })}
    {!jobs.length && <div className="studio-empty-tasks"><ListChecks size={24}/><h3>{filter === 'recent' ? '还没有生成任务' : '没有这类任务'}</h3><p>在 AI 创作里生成视频后，进度会显示在这里。</p><button onClick={onCanvas}>打开创作画布<ArrowRight size={13}/></button></div>}
  </Drawer>
}
