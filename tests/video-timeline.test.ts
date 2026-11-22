import {describe,it,expect} from 'vitest'
import {randomUUID} from 'node:crypto'
import {addVideo,videoAt,videoClips,videoIssues,withVideoClips} from '../packages/events/video.ts'
import {eventSpecSchema,type Asset,type EventDraft} from '../packages/contracts/index.ts'
const a={id:randomUUID(),kind:'video',durationMs:7000} as Asset,b={...a,id:randomUUID()}
const base:EventDraft={id:randomUUID(),name:'多视频',assetId:a.id,durationMs:2000,actions:[],fit:'cover',muted:true}
describe('video timeline',()=>{
 it('rejects shortening the performance through an existing video clip',()=>{const spec=addVideo(base,b).spec;spec.durationMs=3000;expect(videoIssues(spec)).toContain('视频片段超出演出时长，请延长演出或裁短片段');expect(eventSpecSchema.safeParse(spec).success).toBe(false)})
 it('reads old drafts without mutating and appends repeated or distinct assets',()=>{const before=structuredClone(base);const second=addVideo(base,b);const third=addVideo(second.spec,a);expect(base).toEqual(before);expect(videoClips(third.spec).map(c=>[c.assetId,c.atMs,c.durationMs])).toEqual([[a.id,0,2000],[b.id,2000,7000],[a.id,9000,7000]]);expect(third.spec.durationMs).toBe(16000);expect(eventSpecSchema.safeParse(third.spec).success).toBe(true)})
 it('maps seeks at cuts, source trims, gaps and the last frame into the right source',()=>{const spec=withVideoClips(base,[{id:randomUUID(),assetId:a.id,atMs:0,inMs:2000,durationMs:500},{id:randomUUID(),assetId:b.id,atMs:900,inMs:3000,durationMs:1100}]);expect(videoAt(spec,499)?.sourceMs).toBe(2499);expect(videoAt(spec,500)).toBeUndefined();expect(videoAt(spec,900)?.sourceMs).toBe(3000);expect(videoAt(spec,1300)?.clip.assetId).toBe(b.id);expect(videoAt(spec,2000)?.sourceMs).toBeCloseTo(4099.99);expect(videoAt(spec,200)?.clip.assetId).toBe(a.id)})
 it('refuses overlaps, missing media and out-of-source trims without discarding actions',()=>{expect(()=>addVideo(base,b,1000)).toThrow('空闲');const next=addVideo(base,b).spec;next.videoClips![1].inMs=5000;expect(videoIssues(next,[a,b])).toContain('视频裁剪范围超出源素材时长');next.videoClips![1].atMs=1000;expect(eventSpecSchema.safeParse(next).success).toBe(false);expect(videoIssues(next,[a])).toContain('视频裁剪范围超出源素材时长')})
})
