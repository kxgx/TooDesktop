import type { Asset, EventDraft, VideoClip } from '../contracts/index.ts'

// Legacy drafts remain readable without rewriting their stored representation.
export function videoClips(spec: EventDraft): VideoClip[] {
  return spec.videoClips ? [...spec.videoClips].sort((a,b)=>a.atMs-b.atMs) : spec.assetId ? [{id:spec.id,assetId:spec.assetId,atMs:0,inMs:0,durationMs:spec.durationMs}] : []
}
export function videoAssetIds(spec: EventDraft) { return [...new Set(videoClips(spec).map(c=>c.assetId))] }
export function videoAt(spec: EventDraft, ms: number) {
  const clips=videoClips(spec), time=Math.min(Math.max(0,ms),Math.max(0,spec.durationMs-.01))
  const clip=clips.find(c=>time>=c.atMs&&time<c.atMs+c.durationMs)
  return clip ? {clip,sourceMs:clip.inMs+time-clip.atMs} : undefined
}
export function videoFrameAt(spec:EventDraft,ms:number){
 const at=videoAt(spec,ms);if(at)return {...at,hold:false}
 if(spec.videoEditing?.gapFill!=='hold')return undefined
 const clip=videoClips(spec).findLast(c=>c.atMs+c.durationMs<=ms)
 return clip?{clip,sourceMs:clip.inMs+Math.max(0,clip.durationMs-40),hold:true}:undefined
}
export function withVideoClips(spec:EventDraft, clips:VideoClip[]):EventDraft {
  const sorted=[...clips].sort((a,b)=>a.atMs-b.atMs)
  return {...spec,assetId:sorted[0]?.assetId||null,videoClips:sorted,durationMs:Math.max(spec.durationMs,...sorted.map(c=>c.atMs+c.durationMs))}
}
export function videoIssues(spec:EventDraft,assets?:Asset[]) {
  const clips=videoClips(spec),issues:string[]=[]
  if(clips.length>32)issues.push('每场演出最多32个视频片段')
  for(let i=0;i<clips.length;i++){
    const c=clips[i],asset=assets?.find(a=>a.id===c.assetId)
    if(c.atMs<0||c.inMs<0||c.durationMs<100||!Number.isSafeInteger(c.atMs+c.durationMs)||!Number.isSafeInteger(c.inMs+c.durationMs))issues.push('视频时间须为非负有效毫秒数，片段至少0.1秒')
    if(c.atMs+c.durationMs>spec.durationMs)issues.push('视频片段超出演出时长，请延长演出或裁短片段')
    if(i&&clips[i-1].atMs+clips[i-1].durationMs>c.atMs)issues.push('该位置已有视频，请移至空白处或片段末尾')
    if(assets&&(!asset||asset.kind!=='video'||c.inMs+c.durationMs>(asset.durationMs||0)+100))issues.push('视频裁剪范围超出源素材时长')
  }
  return [...new Set(issues)]
}
export function addVideo(spec:EventDraft,asset:Asset,atMs?:number) {
  const clips=videoClips(spec), at=Math.round(atMs??Math.max(0,...clips.map(c=>c.atMs+c.durationMs)))
  const next=clips.find(c=>c.atMs>=at), duration=Math.min(asset.durationMs||0,next?next.atMs-at:Infinity)
  if(clips.some(c=>at>=c.atMs&&at<c.atMs+c.durationMs)||duration<100)throw Error('此处没有空闲视频时间，请移至片段末尾或先裁短片段')
  const clip:VideoClip={id:crypto.randomUUID(),assetId:asset.id,atMs:at,inMs:0,durationMs:Math.round(duration)}
  const result=withVideoClips(spec,[...clips,clip]),issues=videoIssues(result)
  if(issues.length)throw Error(issues[0]);return {spec:result,clip}
}
