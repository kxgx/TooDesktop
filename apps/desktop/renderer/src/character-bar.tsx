import { Check, Plus } from 'lucide-react'
import type { Command, Snapshot } from '../../../../packages/contracts/index.ts'
import type { CharacterSummary } from '../../../../packages/contracts/characters.ts'
import { visibleCharacterOutfits } from '../../../../packages/core/character-catalog.ts'
import { characterArt } from './character-art.ts'
import type { CharacterSection } from './character-editor.tsx'
import './characters.css'

const builtinPortrait = characterArt(visibleCharacterOutfits[0]).cover

export function CharacterAvatar({ character, size = 36 }: { character: Pick<CharacterSummary, 'name' | 'builtin' | 'portrait' | 'avatar'>; size?: number }) {
  return <span className="character-avatar" style={{ width: size, height: size }}>
    {character.builtin ? <img src={builtinPortrait} alt=""/> : character.avatar ? <img className="own" src={character.avatar} alt=""/> : character.portrait ? <img src={character.portrait} alt=""/> : <b>{character.name.slice(0, 1)}</b>}
  </span>
}

/**
 * 主页第一层 (R027): every character in one row — click to switch (chat, orb and voice follow; the desktop does not
 * change until 设为桌面) — then who she is and the way into her settings.
 */
export function CharacterBar({ snapshot, request, onOpen, onNew, onContinue }: { snapshot: Snapshot; request(c: Command, message?: string): Promise<unknown>; onOpen(id: string, section: CharacterSection): void; onNew(): void; /** A draft (创建 not finished) opens the wizard where it stopped. */ onContinue?(id: string): void }) {
  const state = snapshot.characters
  if (!state) return null
  const current = state.list.find(c => c.id === state.active) ?? state.list[0]
  const record = state.characters.find(c => c.id === current.id)
  const intro = record?.source.description.split(/[。！？!?\n]/)[0]?.trim()
  return <section className="character-bar" aria-label="角色">
    <div className="character-bar-list" role="group" aria-label="切换角色">
      {state.list.map(c => {
        const active = c.id === state.active
        const draft = state.characters.find(x => x.id === c.id)?.status === 'draft'
        return <button key={c.id} className={`character-bar-item ${draft ? 'draft' : ''}`} aria-pressed={active} disabled={!!state.busy} title={draft ? `${c.name}（草稿，点一下接着创建）` : active ? `${c.name}（当前角色）` : `切换到 ${c.name}`}
          onClick={() => { if (draft && onContinue) { onContinue(c.id); return } if (!active) void request({ type: 'character.activate', id: c.id }, `已切换到 ${c.name}。聊天和悬浮球现在是 TA。`).catch(() => {}) }}>
          <CharacterAvatar character={c}/>
          <span>{c.name}</span>
          {draft && <small className="character-bar-draft">草稿</small>}
          {active && <Check size={12} aria-label="当前角色"/>}
        </button>
      })}
      <button className="character-bar-item new" onClick={onNew} title="新建一个自己的角色"><span className="character-avatar"><Plus size={16}/></span><span>新建角色</span></button>
    </div>
    <div className="character-bar-who">
      <div className="character-bar-name"><strong>{current.name}</strong>{intro && <small title={intro}>{intro}</small>}</div>
      <button className="text-button" onClick={() => onOpen(current.id, 'card')}>人设</button>
      {!current.builtin && <button className="text-button" onClick={() => onOpen(current.id, 'voice')}>声音</button>}
      <button className="text-button" onClick={() => onOpen(current.id, current.builtin ? 'prefs' : 'basic')}>角色设置</button>
    </div>
  </section>
}
