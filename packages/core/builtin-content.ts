import {createHash} from 'node:crypto'
import {createReadStream} from 'node:fs'
import {readFile,lstat,rm} from 'node:fs/promises'
import {join} from 'node:path'
import {z} from 'zod'
import {draftSchema,type Asset} from '../contracts/index.ts'
import {visibleCharacterOutfitIds} from './character-catalog.ts'
import type {Store,MediaInfo} from './store.ts'

export const finalMediaKinds=['idle','tablet','office','good-shot','wipe','drag','dj'] as const
export const dailyMediaKinds=['idle','tablet','office'] as const
export const finalBuiltinCatalogSchema=z.object({
 version:z.literal(2),release:z.string().regex(/^final-\d{8}(?:-[a-z0-9]+)?$/),
 outfits:z.array(z.object({id:z.string(),name:z.string().min(1)}).strict()).min(1).max(60),
 media:z.array(z.object({id:z.string().uuid(),outfitId:z.string(),kind:z.enum(finalMediaKinds),file:z.string().regex(/^[a-z0-9-]+\.mp4$/),name:z.string().min(1),bytes:z.number().int().positive(),sha256:z.string().regex(/^[a-f0-9]{64}$/),sourceSha256:z.string().regex(/^[a-f0-9]{64}$/).optional(),width:z.number().int().positive(),height:z.number().int().positive(),durationMs:z.number().int().positive()}).strict()).min(7).max(420),
 events:z.array(z.object({id:z.string().uuid(),name:z.string().min(1),mediaId:z.string().uuid(),spec:draftSchema}).strict()).min(3).max(180)
}).strict()
export type FinalBuiltinCatalog=z.infer<typeof finalBuiltinCatalogSchema>
export type FinalCatalogInfo={release:string;sha256:string;media:(FinalBuiltinCatalog['media'][number]&{assetId:string})[];eventIds:string[]}
export type StagedBuiltinAsset={asset:Asset;file:string;media:FinalBuiltinCatalog['media'][number]}
// Refresh installed media in place without retiring assets or republishing scripts: the default outfit may
// change its videos outright; every outfit may swap in a re-encoded copy of the same video (release packages).
export function isDefaultSkinMediaUpdate(c:FinalBuiltinCatalog,prior:FinalCatalogInfo){
 return c.release!==prior.release&&c.media.length===prior.media.length&&c.events.length===prior.eventIds.length&&c.events.every(e=>prior.eventIds.includes(e.id))&&prior.media.every(old=>{const next=c.media.find(m=>m.id===old.id);return !!next&&Object.entries(next).every(([key,value])=>['bytes','sha256','sourceSha256'].includes(key)||old.outfitId==='original-4k-v1'&&['width','height','durationMs'].includes(key)||old[key as keyof typeof old]===value)})
}
// One explicitly approved label correction; it cannot change bytes, identities or affiliations.
export function isDefaultSkinLabelUpdate(c:FinalBuiltinCatalog,prior:FinalCatalogInfo){
 return c.release===prior.release&&c.media.length===prior.media.length&&c.events.length===prior.eventIds.length&&c.events.every(e=>prior.eventIds.includes(e.id))&&prior.media.some(m=>m.outfitId==='original-4k-v1'&&m.name.startsWith('原版 4K · '))&&prior.media.every(old=>{const next=c.media.find(m=>m.id===old.id);return !!next&&Object.entries(next).every(([key,value])=>key==='name'?value===(old.outfitId==='original-4k-v1'?old.name.replace(/^原版 4K · /,'默认皮肤 · '):old.name):old[key as keyof typeof old]===value)})
}
export function validateFinalCatalog(raw:unknown){
 const c=finalBuiltinCatalogSchema.parse(raw),outfits=new Set(c.outfits.map(o=>o.id))
 if(outfits.size!==c.outfits.length||c.outfits.some(o=>!visibleCharacterOutfitIds.includes(o.id)))throw Error('最终素材装扮目录无效')
 if(c.media.length!==outfits.size*7||new Set(c.media.map(m=>m.id)).size!==c.media.length||new Set(c.media.map(m=>m.file)).size!==c.media.length)throw Error('最终素材身份或数量不一致')
 for(const id of outfits){const own=c.media.filter(m=>m.outfitId===id);if(own.length!==7||new Set(own.map(m=>m.kind)).size!==7)throw Error('每套装扮需要七条独立最终视频')}
 if(c.events.length!==outfits.size*3||new Set(c.events.map(e=>e.id)).size!==c.events.length)throw Error('最终互动目录无效')
 for(const e of c.events){const m=c.media.find(m=>m.id===e.mediaId);if(!m||!['good-shot','wipe','drag'].includes(m.kind)||e.spec.id!==e.id||e.spec.assetId!==m.id||e.spec.videoClips?.length!==1||e.spec.videoClips[0].assetId!==m.id)throw Error('互动素材引用无效')}
 if(new Set(c.events.map(e=>e.mediaId)).size!==c.events.length)throw Error('最终互动不能重复共用其他视频')
 return c
}
export async function ensureFinalBuiltinContent(store:Store,directory:string,probe:(id:string,kind:Asset['kind'])=>Promise<MediaInfo>,signal=new AbortController().signal,progress:((stage:string,done:number,total:number)=>void)=()=>{}){
 const text=await readFile(join(directory,'catalog.json'),'utf8'),catalog=validateFinalCatalog(JSON.parse(text)),sha256=createHash('sha256').update(text).digest('hex'),prior=store.finalCatalogInfo()
 const labelUpdate=!!prior&&isDefaultSkinLabelUpdate(catalog,prior)
 if(prior?.release===catalog.release){if(prior.sha256===sha256)return catalog.events;if(!labelUpdate)throw Error('最终素材目录已安装，请使用新的目录版本')}
 const additive=!!prior&&catalog.media.length>prior.media.length&&prior.media.every(old=>{const next=catalog.media.find(m=>m.id===old.id);return !!next&&Object.entries(next).every(([key,value])=>old[key as keyof typeof old]===value)})&&prior.eventIds.every(id=>catalog.events.some(e=>e.id===id))
 const refresh=!!prior&&isDefaultSkinMediaUpdate(catalog,prior)
 const incoming=labelUpdate?[]:refresh?catalog.media.filter(m=>prior!.media.find(old=>old.id===m.id)!.sha256!==m.sha256):additive?catalog.media.filter(m=>!prior!.media.some(old=>old.id===m.id)):catalog.media
 const staged:StagedBuiltinAsset[]=[]
 try{
  // Validate every source before staging or changing the library.
  if(refresh)for(const m of incoming){const old=prior!.media.find(old=>old.id===m.id)!;const hash=createHash('sha256');for await(const chunk of createReadStream(store.assetPath(old.assetId),{signal}))hash.update(chunk);if(hash.digest('hex')!==old.sha256)throw Error('当前素材已修改，不能自动替换：'+m.name)}
  for(const [index,m] of catalog.media.entries()){signal.throwIfAborted();const path=join(directory,m.file),s=await lstat(path);if(!s.isFile()||s.isSymbolicLink()||s.size!==m.bytes)throw Error('最终视频文件无效：'+m.name);const hash=createHash('sha256');for await(const chunk of createReadStream(path,{signal}))hash.update(chunk);if(hash.digest('hex')!==m.sha256)throw Error('最终视频校验失败：'+m.name);progress('校验最终视频',index+1,catalog.media.length*2)}
  for(const [index,m] of incoming.entries()){signal.throwIfAborted();await store.importFile(join(directory,m.file),async(id,kind)=>{const info=await probe(id,kind);if(info.width!==m.width||info.height!==m.height||Math.abs((info.durationMs||0)-m.durationMs)>120)throw Error('最终视频探测不一致：'+m.name);return info},'sample',undefined,signal,(asset,file)=>{asset.name=m.name;staged.push({asset,file,media:m})});progress('解码最终视频',catalog.media.length+index+1,catalog.media.length+incoming.length)}
  signal.throwIfAborted()
  if(labelUpdate)store.renameDefaultSkinCatalog(catalog,sha256)
  else if(refresh)store.refreshDefaultSkinCatalog(catalog,sha256,staged)
  else if(additive)store.appendFinalCatalog(catalog,sha256,staged)
  else store.installFinalCatalog(catalog,sha256,staged)
  return catalog.events
 }catch(error){await Promise.allSettled(staged.flatMap(s=>[rm(join(store.root,'assets',s.file),{force:true}),rm(join(store.root,'assets',s.file.replace(/\.[^.]+$/,'.thumb.png')),{force:true})]));throw error}
}
