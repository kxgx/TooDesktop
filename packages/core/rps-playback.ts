import type {RpsClip,RpsMedia,RpsSubtitleCue} from '../contracts/rps.ts'

export const rpsSubtitleAt=(cues:readonly RpsSubtitleCue[],timeMs:number)=>Number.isFinite(timeMs)?cues.find(c=>timeMs>=c.startMs&&timeMs<c.endMs)?.text??'':''

// Joins belong to each independently authored outfit, never the old template.
// Preserve every new throw/reaction; match only the return to its own idle pose.
export const rpsJoin=(clip:RpsClip,media:readonly RpsMedia[])=>{
 const asset=media.find(a=>a.name===clip)
 return {entryMs:asset?.entryMs??0,idleMs:asset?.idleMs??0}
}
export const rpsMinimumPlayMs=(clip:RpsClip,media:readonly RpsMedia[])=>{
 const asset=media.find(a=>a.name===clip)
 return Math.max(1000,(asset?.durationMs??0)-rpsJoin(clip,media).entryMs-300)
}
