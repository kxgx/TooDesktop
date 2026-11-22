import type {Asset,DesktopLayout,EventDraft,VideoClip} from '../contracts/index.ts'
import {draftSchema,windowTimelineIssues} from '../contracts/index.ts'
import {mouseSequenceIssues} from '../contracts/mouse.ts'
import {actionSpan} from './animation.ts'
import {overlaps} from './timeline.ts'
import {videoClips,videoIssues,withVideoClips} from './video.ts'

export const videoEditing=(spec:EventDraft)=>spec.videoEditing||{autoJoin:true,tailMs:0,gapFill:'hold' as const}
export const videoEnd=(spec:EventDraft)=>Math.max(0,...videoClips(spec).map(c=>c.atMs+c.durationMs))
export const contentEnd=(spec:EventDraft,desktop?:DesktopLayout)=>Math.max(500,videoEnd(spec),...spec.actions.map(a=>a.atMs+Math.max(1,actionSpan(a,desktop))))
export function fitContent(spec:EventDraft,desktop?:DesktopLayout):EventDraft {
 const settings=videoEditing(spec),durationMs=contentEnd(spec,desktop)+settings.tailMs
 if(!Number.isSafeInteger(durationMs))throw Error('演出时间超出可精确表示的范围')
 return {...spec,videoEditing:settings,durationMs}
}
export function linkAction(spec:EventDraft,actionId:string,clipId?:string):EventDraft{
 const action=spec.actions.find(a=>a.id===actionId),clip=videoClips(spec).find(c=>c.id===clipId)
 if(!action)throw Error('动作不存在')
 if(spec.tracks?.some(t=>t.id===action.trackId&&t.locked))throw Error('请先解锁动作所在轨道')
 const actionLinks=(spec.actionLinks||[]).filter(l=>l.actionId!==actionId)
 if(clip){if(action.atMs<clip.atMs||action.atMs>=clip.atMs+clip.durationMs)throw Error('动作开始时间不在这段视频内，请先移动动作再关联');actionLinks.push({actionId,clipId:clip.id,sourceMs:clip.inMs+action.atMs-clip.atMs})}
 return {...spec,videoClips:videoClips(spec),actionLinks}
}
export function linkNewAction(spec:EventDraft,actionId:string){const a=spec.actions.find(a=>a.id===actionId);if(!a||['show-desktop','restore-windows'].includes(a.kind))return spec;const clip=videoClips(spec).find(c=>a.atMs>=c.atMs&&a.atMs<c.atMs+c.durationMs);return clip?linkAction(spec,actionId,clip.id):spec}

// Atomic edit: resolve source-frame links, check locked tracks and cursor streams,
// then derive the script end. Native actions retain their absolute-time contract.
export function commitVideoEdit(before:EventDraft,next:EventDraft,assets?:Asset[],desktop?:DesktopLayout):EventDraft{
 const clips=videoClips(next),links=(next.actionLinks||[]).filter(l=>next.actions.some(a=>a.id===l.actionId))
 const actions=next.actions.map(a=>{const link=links.find(l=>l.actionId===a.id);if(!link)return a;const c=clips.find(c=>c.id===link.clipId);if(!c||link.sourceMs<c.inMs||link.sourceMs>=c.inMs+c.durationMs)throw Error('裁剪会移除关联动作的画面，请先移动动作或改为整场时间');return {...a,atMs:c.atMs+link.sourceMs-c.inMs}})
 for(const a of before.actions){const after=actions.find(n=>n.id===a.id);if((!after||after.atMs!==a.atMs)&&before.tracks?.some(t=>t.id===a.trackId&&t.locked))throw Error('此修改会影响锁定轨道中的关联动作，请先解锁')}
 const result=fitContent({...withVideoClips(next,clips),actions,actionLinks:links},desktop)
 const prior=new Set([...mouseSequenceIssues(before.actions,before.durationMs),...windowTimelineIssues(before.actions)])
 const errors=[...videoIssues(result,assets),...mouseSequenceIssues(actions,result.durationMs).filter(e=>!prior.has(e)),...windowTimelineIssues(actions).filter(e=>!prior.has(e))]
 for(const a of actions)for(const b of actions)if(a.id<b.id&&a.trackId&&a.trackId===b.trackId&&overlaps(a,b,desktop)){const oldA=before.actions.find(x=>x.id===a.id),oldB=before.actions.find(x=>x.id===b.id);if(!oldA||!oldB||!overlaps(oldA,oldB,desktop))errors.push('关联动作移动后发生同轨重叠，请先调整动作轨道')}
 if(errors.length)throw Error(errors[0]);draftSchema.parse(result);return result
}
export function deleteVideoClip(spec:EventDraft,id:string,leaveGap=false,assets?:Asset[],desktop?:DesktopLayout){
 const clips=videoClips(spec),clip=clips.find(c=>c.id===id);if(!clip)throw Error('视频片段不存在')
 const linked=new Set((spec.actionLinks||[]).filter(l=>l.clipId===id).map(l=>l.actionId))
 const join=videoEditing(spec).autoJoin&&!leaveGap
 const remaining=clips.filter(c=>c.id!==id).map(c=>join&&c.atMs>=clip.atMs+clip.durationMs?{...c,atMs:c.atMs-clip.durationMs}:c)
 let next:EventDraft={...spec,videoClips:remaining,actions:spec.actions.filter(a=>!linked.has(a.id)),actionLinks:spec.actionLinks?.filter(l=>l.clipId!==id)}
 if(leaveGap)next={...next,videoEditing:{...videoEditing(spec),tailMs:Math.max(0,spec.durationMs-contentEnd(next,desktop))}}
 next=commitVideoEdit(spec,next,assets,desktop)
 const following=videoClips(next).find(c=>c.atMs>=clip.atMs),last=videoClips(next).at(-1)
 return {spec:next,seekMs:following?.atMs??(last?Math.max(last.atMs,last.atMs+last.durationMs-40):0),selectedId:following?.id??last?.id}
}
function reposition(spec:EventDraft,order:VideoClip[]){const old=videoClips(spec);let at=old[0]?.atMs||0;return order.map((c,i)=>{if(i)at+=Math.max(0,old[i].atMs-old[i-1].atMs-old[i-1].durationMs);const result={...c,atMs:at};at+=c.durationMs;return result})}
export function reorderVideoClip(spec:EventDraft,id:string,index:number,assets?:Asset[],desktop?:DesktopLayout){const clips=videoClips(spec),old=clips.findIndex(c=>c.id===id);if(old<0)return spec;const [clip]=clips.splice(old,1);clips.splice(Math.max(0,Math.min(clips.length,index)),0,clip);return commitVideoEdit(spec,{...spec,videoClips:reposition(spec,clips)},assets,desktop)}
export function changeVideoClip(spec:EventDraft,id:string,patch:Partial<VideoClip>,assets?:Asset[],desktop?:DesktopLayout){
 const clips=videoClips(spec),clip=clips.find(c=>c.id===id);if(!clip)throw Error('视频片段不存在')
 if(videoEditing(spec).autoJoin&&patch.atMs!==undefined&&patch.inMs===undefined&&patch.durationMs===undefined){const others=clips.filter(c=>c.id!==id),index=others.filter(c=>patch.atMs!>=c.atMs+c.durationMs/2).length;return reorderVideoClip(spec,id,index,assets,desktop)}
 const changed={...clip,...patch},auto=videoEditing(spec).autoJoin
 if(auto&&patch.inMs!==undefined&&patch.atMs!==undefined)changed.atMs=clip.atMs
 const delta=changed.atMs+changed.durationMs-clip.atMs-clip.durationMs
 return commitVideoEdit(spec,{...spec,videoClips:clips.map(c=>c.id===id?changed:auto&&c.atMs>=clip.atMs+clip.durationMs?{...c,atMs:c.atMs+delta}:c)},assets,desktop)
}
export function insertVideoClip(spec:EventDraft,asset:Asset,atMs?:number,assets?:Asset[],desktop?:DesktopLayout){
 const clips=videoClips(spec),auto=videoEditing(spec).autoJoin
 if(clips.length>=32)throw Error('每场演出最多32个视频片段')
 let at=atMs===undefined?videoEnd(spec):Math.round(atMs),index=clips.length
 if(auto&&atMs!==undefined){index=clips.filter(c=>at>=c.atMs+c.durationMs/2).length;at=index<clips.length?clips[index].atMs:videoEnd(spec)}
 const next=clips.find(c=>c.atMs>=at)
 const room=auto?Infinity:(next?next.atMs-at:Infinity)
 const durationMs=Math.round(Math.min(asset.durationMs||0,room))
 if(durationMs<100)throw Error('此处的空隙不足0.1秒，请调整位置或开启自动衔接')
 const clip:VideoClip={id:crypto.randomUUID(),assetId:asset.id,atMs:at,inMs:0,durationMs}
 const list=clips.map((c,i)=>auto&&i>=index?{...c,atMs:c.atMs+durationMs}:c)
 return {clip,spec:commitVideoEdit(spec,{...spec,videoClips:[...list,clip]},assets,desktop)}
}
export function splitVideoClip(spec:EventDraft,id:string,atMs:number,assets?:Asset[],desktop?:DesktopLayout){const clips=videoClips(spec),clip=clips.find(c=>c.id===id);if(!clip)throw Error('请先选择视频');const offset=Math.round(atMs-clip.atMs);if(offset<100||offset>clip.durationMs-100||clips.length>=32)throw Error('请在片段内部进行分割，每段至少0.1秒，最多32段');const right={...clip,id:crypto.randomUUID(),atMs:clip.atMs+offset,inMs:clip.inMs+offset,durationMs:clip.durationMs-offset};return{clip:right,spec:commitVideoEdit(spec,{...spec,videoClips:clips.flatMap(c=>c.id===id?[{...clip,durationMs:offset},right]:[c]),actionLinks:spec.actionLinks?.map(l=>l.clipId===id&&l.sourceMs>=right.inMs?{...l,clipId:right.id}:l)},assets,desktop)}}
export function replaceVideoClip(spec:EventDraft,id:string,asset:Asset,assets?:Asset[],desktop?:DesktopLayout){const clip=videoClips(spec).find(c=>c.id===id);if(!clip)throw Error('请先选择片段');if((asset.durationMs||0)<clip.durationMs)throw Error('新视频短于当前片段，请先裁短片段再替换');return commitVideoEdit(spec,{...spec,videoClips:videoClips(spec).map(c=>c.id===id?{...c,assetId:asset.id,inMs:0}:c),actionLinks:spec.actionLinks?.map(l=>l.clipId===id?{...l,sourceMs:l.sourceMs-clip.inMs}:l)},assets,desktop)}
