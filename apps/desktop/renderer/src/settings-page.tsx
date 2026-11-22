import { useEffect, useRef, useState } from 'react'
import { ArrowUpRight, CircleDot, Cloud, Copy, FolderOpen, Info, Mic, Moon, Monitor, Sparkles, Sun, Cpu } from 'lucide-react'
import type { Command, Snapshot } from '../../../../packages/contracts/index.ts'
import { CompanionSettings } from './companion-settings.tsx'
import { TulingSettings } from './tuling-settings.tsx'
import { ModelGuide } from './model-guide.tsx'
import { GenerationRuntimeSettings } from './generation-runtime.tsx'
import type { Appearance } from './appearance.ts'
import { TourSettingsCard } from './guided-tour.tsx'

export type SettingsSection = 'companion' | 'voice' | 'persona' | 'orb' | 'models' | 'appearance' | 'about'
const sections: { id: SettingsSection; label: string; hint: string; icon: typeof Sparkles }[] = [
  { id: 'companion', label: '运行方式', hint: '本地或自定义在线', icon: Cloud },
  { id: 'voice', label: '语音与设备', hint: '麦克风、扬声器、唤醒词', icon: Mic },
  { id: 'orb', label: '悬浮球', hint: '桌面悬浮球与打开游戏', icon: CircleDot },
  { id: 'models', label: '模型', hint: '下载哪些模型、放在哪里', icon: Cpu },
  { id: 'appearance', label: '外观', hint: '浅色、深色或跟随系统', icon: Sun },
  { id: 'about', label: '关于与诊断', hint: '版本、运行状态和日志', icon: Info },
]

/** A real settings page (it used to be a "运行与诊断" drawer with nothing a user would change). */
export function SettingsPage({ snapshot, request, focus, onFocused, packs, onPacks, section, onSection, appearance, onAppearance, copyDiagnostics, diagnosticBusy }: {
  focus?: 'h3'; onFocused?(): void
  /** Model packs dropped anywhere in the window, to import here. */
  packs?: string[]; onPacks?(): void
  snapshot: Snapshot; request(command: Command, message?: string): Promise<unknown>
  section: SettingsSection; onSection(section: SettingsSection): void
  appearance: Appearance; onAppearance(value: Appearance): void
  copyDiagnostics(): Promise<void>; diagnosticBusy: boolean
}) {
  // Opened from AI 创作 → 准备模型: show the video generation setup itself, not the chat model list above it.
  const h3 = useRef<HTMLDetailsElement>(null)
  useEffect(() => {
    if (focus !== 'h3' || section !== 'models' || !h3.current) return
    h3.current.open = true; h3.current.scrollIntoView({ block: 'start', behavior: 'smooth' }); onFocused?.()
  }, [focus, section]) // eslint-disable-line react-hooks/exhaustive-deps
  const [pending, setPending] = useState(false)
  const run = (command: Command, message = '') => { setPending(true); void request(command, message).catch(() => {}).finally(() => setPending(false)) }
  const problems = snapshot.health.filter(h => h.status !== 'ready')
  return <div className="settings-page">
    <nav className="settings-nav" aria-label="设置分类">
      <h1>设置</h1>
      {sections.map(s => <button key={s.id} className={section === s.id ? 'active' : ''} aria-current={section === s.id ? 'page' : undefined} onClick={() => onSection(s.id)}>
        <s.icon size={16}/><span><strong>{s.label}</strong><small>{s.hint}</small></span>
        {s.id === 'about' && problems.length > 0 && <i className="settings-dot" aria-label="有需要处理的问题"/>}
      </button>)}
    </nav>
    <div className="settings-content">
      {section === 'companion' && <section aria-label="运行方式"><header><h2>运行方式</h2><p>选择本地或自定义在线，修改即时生效。</p></header>
        <div className="settings-card"><TulingSettings part="way" assets={snapshot.assets} onModels={() => onSection('models')}/></div>
      </section>}
      {section === 'voice' && <section aria-label="语音与设备"><header><h2>语音与设备</h2><p>麦克风、扬声器、语音回复与唤醒词。</p></header>
        <div className="settings-card"><TulingSettings part="voice" assets={snapshot.assets}/></div>
      </section>}
      {section === 'persona' && <section aria-label="角色与记忆"><header><h2>角色与记忆</h2><p>角色卡、你的资料与长期记忆。</p></header>
        <div className="settings-card"><TulingSettings part="persona" assets={snapshot.assets}/></div>
      </section>}
      {section === 'orb' && <section aria-label="悬浮球"><header><h2>悬浮球</h2><p>桌面悬浮球的对话、显示与打开游戏。</p></header>
        <div className="settings-card"><CompanionSettings snapshot={snapshot} request={request}/></div>
      </section>}
      {section === 'models' && <section aria-label="模型设置"><header><h2>模型</h2><p>本地运行所需的模型。导入模型包可一次完成配置，也可按清单逐项下载。模型包：语音（约 6.5 GB）、对话与语音（约 27 GB）、本地视频生成 H3、全部模型；后两者仅适用于 x64 + NVIDIA。</p></header>
        <div className="settings-card"><ModelGuide incoming={packs} onIncoming={onPacks}/></div>
        <details ref={h3} className="settings-card settings-more"><summary>更多：本地视频生成 · MiniMax H3</summary><GenerationRuntimeSettings runtime={snapshot.h3Runtime} pending={pending} request={request}/></details>
      </section>}
      {section === 'appearance' && <section aria-label="外观设置"><header><h2>外观</h2><p>选择界面颜色。壁纸和人物图片不会被改变颜色。</p></header>
        <div className="settings-card settings-choices" role="radiogroup" aria-label="界面主题">
          {([['system', '跟随系统', Monitor], ['light', '浅色', Sun], ['dark', '深色', Moon]] as const).map(([value, label, Icon]) =>
            <button key={value} role="radio" aria-checked={appearance === value} className={appearance === value ? 'selected' : ''} onClick={() => onAppearance(value)}><Icon size={18}/>{label}</button>)}
        </div>
      </section>}
      {section === 'about' && <section aria-label="关于与诊断"><header><h2>关于与诊断</h2><p>TooDesktop {__APP_VERSION__}</p></header>
        <div className="settings-card">
          <h3>运行状态</h3>
          {snapshot.health.map(h => <div className="settings-status" key={h.id}>
            <i className={`status-mark ${h.status !== 'ready' ? 'warning' : ''}`}/>
            <div><strong>{h.label}</strong>{h.status !== 'ready' && <div className="settings-hint">{h.status === 'missing' ? '还没有安装，部分功能暂时不能用。' : '暂时没有连上，重启 TooDesktop 通常可以恢复。'}<details><summary>详情</summary>{h.detail}</details></div>}</div>
            <span className={h.status === 'ready' ? 'ok' : 'warn'}>{h.status === 'ready' ? '正常' : h.status === 'missing' ? '未安装' : '需要处理'}</span>
          </div>)}
          {snapshot.event.phase === 'failed' && <div className="settings-status"><i className="status-mark warning"/><div><strong>最近一次演出没有完成</strong><details><summary>详情</summary>{snapshot.event.error}</details></div><span className="warn">已终止</span></div>}
        </div>
        <TourSettingsCard/>
        <div className="settings-card">
          <h3>遇到问题</h3>
          <p className="settings-note">诊断信息会自动隐藏用户目录与访问令牌。</p>
          <div className="settings-actions">
            <button className="primary" disabled={diagnosticBusy} onClick={() => void copyDiagnostics()}><Copy size={15}/>{diagnosticBusy ? '正在生成…' : '复制诊断信息'}</button>
            <button onClick={() => run({ type: 'app.open-logs' })}>打开日志文件夹<ArrowUpRight size={14}/></button>
            <button onClick={() => run({ type: 'app.open-data' })}><FolderOpen size={14}/>打开数据文件夹</button>
          </div>
        </div>
      </section>}
    </div>
  </div>
}
