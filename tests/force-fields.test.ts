import { expect, it } from 'vitest'
import { randomUUID } from 'node:crypto'
import { createAction, createIconScenePlayer, actionSpan } from '../packages/events/animation.ts'
import { compileField, fieldVector, fieldWeight } from '../packages/events/force-fields.ts'
import { actionSchema, eventSpecSchema, type DesktopLayout, type FallAction, type ForceFieldAction } from '../packages/contracts/index.ts'
import { placeAction } from '../packages/events/timeline.ts'
import { fitNewAction } from '../packages/events/editing.ts'

const bounds={x:0,y:0,width:2000,height:1000}
const desktop:DesktopLayout={bounds,primary:bounds,displays:[{bounds,workArea:bounds,primary:true}],iconsVisible:true,icons:[{id:'one',name:'one',x:200,y:200,width:40,height:40,image:'',imageSize:32}]}
const field=(patch:Partial<ForceFieldAction>={}):ForceFieldAction=>({...createAction('force-field',0) as ForceFieldAction,feather:0,...patch})
const launch=(speed=0):FallAction=>{const a=createAction('icons-fall',0) as FallAction;return {...a,staggerMs:0,settleAtBottom:false,motion:{...a.motion,preset:'custom',angleDeg:0,spreadDeg:0,speed,gravity:0,drag:0,spin:0}}}
const sample=(actions:Parameters<typeof createIconScenePlayer>[0],ms:number)=>structuredClone(createIconScenePlayer(actions,desktop).evaluate(ms))

it('starts a field-only scene, including after a long resting interval, with no initial impulse',()=>{
  const f=field({atMs:10003,durationMs:200}),p=createIconScenePlayer([f],desktop)
  expect(p.evaluate(10000).icons[0].x).toBe(0)
  const end=structuredClone(p.evaluate(10250));expect(end.compositing).toBe(true);expect(end.icons[0].x).toBeGreaterThan(30)
  expect(p.evaluate(10350).icons[0].x).toBeGreaterThan(end.icons[0].x+20)
})
it('adds forces as vectors rather than replacing velocity or the preceding impulse',()=>{
  const base=launch(.1),right=field(),left=field({angleDeg:180})
  const normal=sample([base],400).icons[0],cancelled=sample([base,right,left],400).icons[0]
  expect(cancelled.x).toBeCloseTo(normal.x,6);expect(cancelled.y).toBeCloseTo(normal.y,6)
  const one=sample([base,right],400).icons[0].x,two=sample([base,right,field()],400).icons[0].x
  expect(two-normal.x).toBeCloseTo((one-normal.x)*2,6)
})
it('affects an entity entering later, then preserves inertia after leaving and after the field ends',()=>{
  const f=field({region:{x:.2,y:0,width:.15,height:1},angleDeg:-90,durationMs:1800}),base=launch(.6),p=createIconScenePlayer([base,f],desktop)
  expect(p.evaluate(200).icons[0].y).toBe(0)
  expect(p.evaluate(650).icons[0].y).toBeLessThan(-50)
  const a=structuredClone(p.evaluate(1000)).icons[0],b=structuredClone(p.evaluate(1100)).icons[0],c=structuredClone(p.evaluate(1200)).icons[0]
  expect(b.y-a.y).toBeCloseTo(c.y-b.y,4)
})
it('has finite radial cores and smoothly weighted ellipse edges',()=>{
  const f=compileField(field({forceType:'attract',shape:'ellipse',feather:.3}),desktop),out={x:0,y:0,damping:0}
  expect(fieldWeight(f,1,1)).toBe(0)
  expect(fieldWeight(f,1000,1)).toBeLessThan(.01)
  expect(fieldWeight(f,1000,500)).toBe(1)
  fieldVector(f,f.cx,f.cy,out);expect(out.x).toBeCloseTo(0);expect(out.y).toBeCloseTo(0);expect(out.damping).toBe(4)
  fieldVector(f,f.cx+1e-9,f.cy,out);expect(Math.abs(out.x)).toBeLessThan(1e-7)
  const attraction=sample([launch(),field({forceType:'attract'})],300).icons[0]
  const repulsion=sample([launch(),field({forceType:'repel'})],300).icons[0]
  expect(attraction.x).toBeGreaterThan(0);expect(repulsion.x).toBeLessThan(0)
})
it('replays seeking deterministically, does not revive departed icons, and survives explicit reset',()=>{
  const actions=[launch(.2),field({atMs:173,forceType:'attract',durationMs:421}),field({atMs:711,angleDeg:180})],p=createIconScenePlayer(actions,desktop)
  for(let t=0;t<=1200;t+=17)p.evaluate(t)
  const forward=structuredClone(p.evaluate(1200));p.evaluate(0);expect(p.evaluate(1200)).toEqual(forward)
  p.reset();expect(p.evaluate(1200)).toEqual(forward)
  const gone=sample([launch(3),field({atMs:2000,forceType:'attract'})],2400).icons[0]
  expect(gone.opacity).toBe(0)
})
it('keeps a legacy dissolve authoritative instead of recreating its body underneath it',()=>{
  const dissolve={...launch(),style:'dissolve' as const,durationMs:300}
  expect(sample([dissolve,field({atMs:100,forceType:'attract'})],1000).icons[0].opacity).toBe(0)
})
it('validates portable field settings and permits long durations and independent overlapping tracks',()=>{
  const f=field({durationMs:600000});expect(actionSpan(f)).toBe(600000)
  expect(actionSchema.safeParse({...f,strength:Infinity}).success).toBe(false)
  expect(actionSchema.safeParse({...f,center:{x:2,y:0}}).success).toBe(false)
  const draft={id:randomUUID(),name:'fields',assetId:randomUUID(),durationMs:600000,fit:'cover' as const,muted:true,actions:[]}
  const one=placeAction(draft,f),two=placeAction(one,field())
  expect(two.tracks).toHaveLength(2);expect(two.tracks?.every(t=>t.group==='field')).toBe(true)
  expect(eventSpecSchema.safeParse(two).success).toBe(true)
  expect(eventSpecSchema.safeParse({...two,durationMs:300}).success).toBe(false)
  expect(actionSpan(fitNewAction('force-field',500,1000))).toBe(500)
})
