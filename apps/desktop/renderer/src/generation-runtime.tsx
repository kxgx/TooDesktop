import { useState } from 'react'
import { Check, CircleStop, Cpu, Download, HardDrive, RefreshCw } from 'lucide-react'
import type { Command, H3RuntimeStatus, LocalAIStatus } from '../../../../packages/contracts/index.ts'
import { managedModels, type ManagedModelId } from '../../../../packages/contracts/models.ts'
import { Select } from './ui/select.tsx'
type Request = (command: Command, message?: string) => Promise<unknown>
const bytes = (value: number) => value >= 1_000_000_000 ? `${(value / 1_000_000_000).toFixed(value >= 10_000_000_000 ? 1 : 2)} GB` : `${Math.round(value / 1_000_000)} MB`

export function LocalAISettings({status,request,modelId}:{status?:LocalAIStatus;request:Request;modelId?:ManagedModelId}) {
  const [pending,setPending]=useState(false),[error,setError]=useState('')
  if(!status)return null
  const busy=['installing','loading','running'].includes(status.state)
  const download=status.download,issue=error||status.error
  async function action(command:Command){setPending(true);setError('');try{await request(command)}catch(cause){setError(cause instanceof Error?cause.message:'操作未完成，请复制诊断')}finally{setPending(false)}}
  return <section className="h3-setup"><h3 className="studio-settings-heading">共享本地模型</h3><div className="health-row"><Cpu size={16}/><div><strong>{modelId && modelId!=='managed-qwen' ? managedModels.find(m=>m.id===modelId)?.name : 'Qwen3.8 · 文字与视觉理解'}</strong><p role="status">{pending&&!busy?'正在处理请求…':status.stage}</p></div>{busy?<span>{status.stopping?'正在暂停':status.state==='installing'?'安装中':'使用中'}</span>:<button disabled={pending} onClick={()=>void action({type:status.state==='ready'?'ai.runtime.probe':'ai.setup.install',modelId})}>{status.state==='ready'?'检查':status.completedBytes>0?'继续下载':status.state==='error'?'重试下载':'下载模型'}</button>}</div>{status.state==='installing'&&<div className="setup-progress"><progress aria-label="模型安装总进度" max={1} value={status.progress}/><span>{bytes(status.completedBytes)} / {bytes(status.totalBytes)}</span><button disabled={pending||status.stopping} onClick={()=>void action({type:'ai.setup.cancel',modelId})}>{status.stopping?'正在暂停…':'暂停下载'}</button></div>}{download&&status.state!=='ready'&&<p className="setup-note">{download.file} · {bytes(download.completedBytes)} / {bytes(download.totalBytes)}<br/>{download.source}{status.state==='installing'&&download.phase==='downloading'&&` · ${bytes(download.bytesPerSecond)} / 秒`}{download.attempt>1&&` · 第 ${download.attempt} 次连接`}</p>}{issue&&<p role="alert">{issue} <button onClick={()=>void action({type:'app.copy-diagnostics'})}>复制诊断</button></p>}<p className="setup-note">{modelId && modelId!=='managed-qwen'?'助手可选模型，与其他本地模型轮流运行，推理在本机完成。':'助手与 AI 创作共用此模型，推理在本机完成。'}首次下载约 {bytes(status.totalBytes)}，支持暂停续传；连接失败会自动重试。</p></section>
}

function RuntimeStrip({ runtime, busy, onProbe }: { runtime: H3RuntimeStatus; busy: boolean; onProbe(): void }) {
  const setup = runtime.setup, installing = setup?.state === 'installing'
  const setupIncomplete = setup && setup.state !== 'ready'
  const label = setupIncomplete ? setup.stage : runtime.label
  const detail = installing ? `${bytes(setup.completedBytes)} / ${bytes(setup.totalBytes)} · 可暂停并断点续传` : setup?.state === 'failed' ? setup.error || runtime.detail : setupIncomplete ? '选择下方需要的模式；画布项目可先编辑和保存。' : runtime.detail
  return <div className={`generation-runtime generation-runtime-${installing ? 'busy' : runtime.status}`}><i/><div><strong>{label}</strong><span>{detail}</span></div><button className="text-button" disabled={busy || installing} onClick={onProbe}><RefreshCw size={13}/>重新检查</button>{installing && <b style={{ width: `${Math.round(setup.progress * 100)}%` }}/>}</div>
}

function SetupPanel({ runtime, pending, request }: { runtime: H3RuntimeStatus; pending: boolean; request: Request }) {
  const [acceptedLicense, setAcceptedLicense] = useState(false)
  const setup = runtime.setup
  if (!setup) return null
  const installing = setup.state === 'installing'
  const canInstall = setup.licenseAccepted || acceptedLicense
  return <section className="generation-setup"><header><span>本地生成组件</span><small>{setup.engineReady ? '引擎已安装' : '按需下载'}</small></header>
    <div className="setup-engine"><Cpu size={14}/><div><strong>{setup.engineName}</strong><span>独立运行时 · 可替换</span></div>{setup.engineReady && <Check size={14}/>}</div>
    {installing && <div className="setup-progress"><div><span>{setup.stage}</span><strong>{Math.round(setup.progress * 100)}%</strong></div><progress max={1} value={setup.progress}/><small>{bytes(setup.completedBytes)} / {bytes(setup.totalBytes)}</small><button className="text-button" onClick={() => void request({ type: 'generation.setup.cancel' }).catch(() => {})}><CircleStop size={13}/>暂停下载</button></div>}
    {setup.error && <p className="setup-error">{setup.error}</p>}
    {!setup.licenseAccepted && <div className="setup-license"><label><input type="checkbox" checked={acceptedLicense} onChange={event => setAcceptedLicense(event.target.checked)}/><span>我已阅读并接受 MiniMax H3 社区许可及使用限制，确认仅在许可地区使用</span></label><button className="text-button" onClick={() => void request({ type: 'generation.license.open' }).catch(() => {})}>查看许可</button></div>}
    <div className="setup-profiles">{setup.profiles.map(profile => <div key={profile.id}><HardDrive size={14}/><div><strong>{profile.variant === 'fl2va' ? '首尾帧 / 文生视频' : '全参考生成'}</strong><span>{bytes(profile.totalBytes)} · {profile.ready ? '已校验' : profile.installedBytes ? `已下载 ${bytes(profile.installedBytes)}` : '尚未下载'}</span></div>{profile.ready && setup.licenseAccepted ? <span className="setup-ready"><Check size={12}/>可用</span> : <button disabled={pending || installing || !canInstall} title={!canInstall ? '请先阅读并接受 MiniMax H3 社区许可' : undefined} onClick={() => void request({ type: 'generation.setup.install', profileId: profile.id, acceptedLicense: true }).catch(() => {})}><Download size={13}/>{profile.ready ? '启用' : profile.installedBytes ? '继续' : '安装'}</button>}</div>)}</div>
    <p className="setup-note">MiniMax H3 · 模型、ComfyUI 与工作流分别存放，可单独升级或替换。大文件优先使用国内与亚洲镜像。</p>
  </section>
}


export function GenerationRuntimeSettings({runtime,pending,request}:{runtime:H3RuntimeStatus;pending:boolean;request:Request}) { return <><RuntimeStrip runtime={runtime} busy={pending} onProbe={()=>void request({type:'generation.runtime.probe'}).catch(()=>{})}/><SetupPanel runtime={runtime} pending={pending} request={request}/><div className="generation-package"><span>工作流包</span>{runtime.packages.length ? <Select aria-label="当前 H3 生成包" value={runtime.activePackageId||''} disabled={pending||runtime.setup?.state==='installing'} onChange={event=>void request({type:'generation.package.activate',packageId:event.target.value},'已切换本地生成包').catch(()=>{})}><option value="" disabled>选择生成包</option>{runtime.packages.map(pack=><option value={pack.id} key={pack.id}>{pack.name} {pack.version}</option>)}</Select>:<strong>尚未安装</strong>}<small>更换工作流不会改变画布项目。</small></div></> }
