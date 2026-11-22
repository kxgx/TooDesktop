import { useState } from 'react'
import { Check, Download, Pencil, Plus, Trash2, Upload } from 'lucide-react'
import type { CharacterExportResult, CharacterImportResult, CharacterSummary } from '../../../../packages/contracts/characters.ts'
import type { Command, Snapshot } from '../../../../packages/contracts/index.ts'
import { visibleCharacterOutfits } from '../../../../packages/core/character-catalog.ts'
import { characterArt } from './character-art.ts'
import { Modal } from './ui/dialog.tsx'
import { CharacterEditor } from './character-editor.tsx'
import './characters.css'

type Request = (command: Command, message?: string) => Promise<unknown>
const builtinPortrait = characterArt(visibleCharacterOutfits[0]).cover

/** 角色: the built-in 图零零 and the user's own characters — switch, create, edit, share. */
export function CharactersPage({ snapshot, request, onOpenGeneration }: { snapshot: Snapshot; request: Request; onOpenGeneration(projectId: string): void; /** No longer used: 图零零 opens her own 角色设置 (R027). */ onBuiltinSettings(): void }) {
  const state = snapshot.characters
  const [editing, setEditing] = useState<string | 'new'>()
  const [removing, setRemoving] = useState<CharacterSummary>(), [info, setInfo] = useState('')
  if (!state) return <div className="characters-page"><p className="characters-loading">正在加载…</p></div>
  if (editing) return <CharacterEditor key={editing} snapshot={snapshot} request={request} builtin={editing === 'tuling'} initial={editing === 'new' || editing === 'tuling' ? undefined : state.characters.find(c => c.id === editing)} onClose={() => setEditing(undefined)} onOpenGeneration={onOpenGeneration}/>
  const busy = !!state.busy
  return <div className="characters-page">
    <header className="page-heading characters-heading">
      <div><div className="section-kicker">角色 <span>{String(state.list.length).padStart(2, '0')}</span></div><h1>角色<span className="heading-stop"/></h1><p>创建、切换与分享桌面角色。</p></div>
      <div className="characters-actions">
        <button disabled={busy} onClick={() => { setInfo(''); void request({ type: 'character.import' }).then(r => { const added = (r as CharacterImportResult).added; if (added.length) setInfo(`已导入：${added.join('、')}`) }).catch(() => {}) }}><Upload size={14}/>导入</button>
        <button className="primary" disabled={busy} onClick={() => setEditing('new')}><Plus size={14}/>新建角色</button>
      </div>
    </header>
    {(state.busy || info) && <p className="characters-status" role="status">{state.busy ? `${state.busy}…` : info}</p>}
    <section className="characters-grid" aria-label="角色列表">
      {state.list.map(c => {
        const active = state.active === c.id
        return <article key={c.id} className={`character-card ${active ? 'active' : ''}`} aria-current={active ? 'true' : undefined}>
          <div className="character-card-art">
            {c.builtin ? <img src={builtinPortrait} alt=""/> : c.portrait ? <img src={c.portrait} alt=""/> : <span className="character-card-initial">{c.name.slice(0, 1)}</span>}
            {active && <span className="character-card-badge"><Check size={11}/>当前</span>}
            {c.builtin && <span className="character-card-badge builtin">内置</span>}
          </div>
          <div className="character-card-body">
            <strong title={c.name}>{c.name}</strong>
            <span className="character-card-meta">{c.outfits} 套服装 · {c.videos} 段视频{c.expressions ? ` · ${c.expressions} 种表情` : ''}</span>
            {!c.builtin && <ul className="character-card-ready" aria-label="完成情况">
              {([['persona', '人设'], ['portrait', '形象'], ['videos', '动态'], ['voice', '声音']] as const).map(([key, label]) => <li key={key} data-ready={c.ready[key]}>{label}</li>)}
            </ul>}
          </div>
          <footer className="character-card-actions">
            <button className={active ? '' : 'primary'} disabled={active || busy} onClick={() => void request({ type: 'character.activate', id: c.id }, `已切换到 ${c.name}`).catch(() => {})}>{active ? '使用中' : '设为当前'}</button>
            {c.builtin
              ? <button className="icon-button" title="角色设置" aria-label="图零零的角色设置" disabled={busy} onClick={() => setEditing('tuling')}><Pencil size={14}/></button>
              : <>
                <button className="icon-button" title="编辑" aria-label={`编辑 ${c.name}`} disabled={busy} onClick={() => setEditing(c.id)}><Pencil size={14}/></button>
                <button className="icon-button" title="导出角色包" aria-label={`导出 ${c.name}`} disabled={busy} onClick={() => { setInfo(''); void request({ type: 'character.export', id: c.id }).then(r => { const x = r as CharacterExportResult; if (!x.cancelled) setInfo(`已导出：${x.path}`) }).catch(() => {}) }}><Download size={14}/></button>
                <button className="icon-button danger" title="删除" aria-label={`删除 ${c.name}`} disabled={busy} onClick={() => setRemoving(c)}><Trash2 size={14}/></button>
              </>}
          </footer>
        </article>
      })}
      <button className="character-card new" disabled={busy} onClick={() => setEditing('new')}><Plus size={22}/><strong>新建角色</strong><span>从一张图片或一段描述开始</span></button>
    </section>
    {removing && <Modal title="删除角色" className="character-confirm" onClose={() => setRemoving(undefined)}>
      <div className="character-confirm-body"><p>删除“{removing.name}”？TA 的服装、聊天记录和记忆会一起删除，素材库里的图片和视频保留。</p></div>
      <footer className="modal-actions"><span/><button onClick={() => setRemoving(undefined)}>取消</button><button className="danger" onClick={() => { const c = removing; setRemoving(undefined); void request({ type: 'character.remove', id: c.id }, `已删除 ${c.name}`).catch(() => {}) }}>删除</button></footer>
    </Modal>}
  </div>
}
