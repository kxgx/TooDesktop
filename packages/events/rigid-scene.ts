import { compileField, fieldVector } from './force-fields.ts'
import Matter from 'matter-js'
import type {DesktopAction,DesktopIcon,DesktopLayout,FallAction} from '../contracts/index.ts'
import type {IconPose,IconScenePlayer} from './animation.ts'
const {Engine,Bodies,Body,Composite,Sleeping,Events}=Matter
const STEP=1000/120, SCALE=.1
const rectangle=(x:number,y:number,w:number,h:number,options:Matter.IBodyDefinition)=>Bodies.rectangle(x*SCALE,y*SCALE,w*SCALE,h*SCALE,options)
interface Area {index:number;left:number;top:number;right:number;bottom:number;height:number}
interface Helpers {select(a:FallAction,d:DesktopLayout):DesktopIcon[];center(a:FallAction,d:DesktopLayout,i:DesktopIcon[]):{x:number;y:number};launch(a:FallAction,i:DesktopIcon,d:DesktopLayout,c:{x:number;y:number}):{x:number;y:number;area:Area};random(seed:number,id:string):number;legacy(actions:DesktopAction[],d:DesktopLayout):IconScenePlayer}
type Entity={icon:DesktopIcon;pose:IconPose;body?:Matter.Body;engine?:Matter.Engine;area?:Area;action?:FallAction;legacy?:{player:IconScenePlayer;at:number;origin:IconPose};gone:boolean;generation:number;quiet?:number;fade?:number}
type Event={at:number;order:number;action:DesktopAction;id?:string;generation?:number;center?:{x:number;y:number}}
// Actual contacts drive resting positions. No projected landing slots or per-icon raised floors.
export function createRigidScenePlayer(actions:DesktopAction[],desktop:DesktopLayout,h:Helpers):IconScenePlayer {
 const fields=actions.filter(a=>a.kind==='force-field').map(a=>compileField(a,desktop)), vector={x:0,y:0,damping:0}
 const fieldMaterial:FallAction={id:'field-material',atMs:0,kind:'icons-fall',region:{x:0,y:0,width:1,height:1},durationMs:200,staggerMs:0,order:'top-to-bottom',style:'gravity',direction:'down',strength:1,seed:0,settleAtBottom:true,motion:{preset:'custom',emitter:'directional',speed:0,angleDeg:0,spreadDeg:0,gravity:1,drag:.18,spin:0,restitution:.2}}
 let entities:Entity[]=[],engines=new Map<number,Matter.Engine>(),queue:Event[]=[],cursor=0,tick=0,previous=-1,visible=desktop.iconsVisible,shown=false,compositing=false
 const pose=(i:DesktopIcon):IconPose=>({id:i.id,x:0,y:0,rotation:0,scale:1,opacity:1})
 function reset(){for(const e of engines.values()){Composite.clear(e.world,false);Engine.clear(e)}engines=new Map();entities=desktop.icons.map(icon=>({icon,pose:pose(icon),gone:false,generation:0}));queue=actions.map((action,i)=>({at:action.atMs,order:i*2,action})).sort((a,b)=>a.at-b.at||a.order-b.order);cursor=0;tick=0;previous=-1;visible=desktop.iconsVisible;shown=false;compositing=false}
 function remove(e:Entity){if(e.body&&e.engine)Composite.remove(e.engine.world,e.body);e.body=undefined;e.engine=undefined}
 function world(area:Area){let engine=engines.get(area.index);if(engine)return engine;engine=Engine.create({enableSleeping:true,positionIterations:8,velocityIterations:8});engine.gravity.scale=0;Events.on(engine,'collisionStart',({pairs})=>{for(const pair of pairs){const a=pair.bodyA,b=pair.bodyB;if(!a.isStatic&&!a.isSleeping&&a.speed>.008&&!b.isStatic)Sleeping.set(b,false);if(!b.isStatic&&!b.isSleeping&&b.speed>.008&&!a.isStatic)Sleeping.set(a,false)}});const wall={isStatic:true,friction:.6,restitution:0,collisionFilter:{category:2,mask:1}};
 Composite.add(engine.world,[rectangle((area.left+area.right)/2,area.bottom+100,area.right-area.left+400,200,wall),rectangle(area.left-100,(area.top+area.bottom)/2,200,(area.bottom-area.top)*4,wall),rectangle(area.right+100,(area.top+area.bottom)/2,200,(area.bottom-area.top)*4,wall)]);engines.set(area.index,engine);return engine}
 function sync(e:Entity,ms:number){const b=e.body;if(b){e.pose.x=b.position.x/SCALE-e.icon.x-e.icon.width/2;e.pose.y=b.position.y/SCALE-e.icon.y-e.icon.height/2;e.pose.rotation=b.angle*180/Math.PI;if(!e.action!.settleAtBottom){const a=e.area!;if(b.bounds.min.y>a.bottom*SCALE&&b.velocity.y>=0||b.bounds.max.x<a.left*SCALE&&b.velocity.x<=0||b.bounds.min.x>a.right*SCALE&&b.velocity.x>=0||e.action!.motion.gravity===0&&b.bounds.max.y<a.top*SCALE&&b.velocity.y<=0){e.gone=true;remove(e)}}}
 else if(e.legacy){const l=e.legacy,p=l.player.evaluate(ms-l.at).icons[0];Object.assign(e.pose,{x:l.origin.x+p.x,y:l.origin.y+p.y,rotation:l.origin.rotation+p.rotation,scale:l.origin.scale*p.scale});e.fade=p.opacity;if(p.opacity<=.001)e.gone=true}
 e.pose.opacity=visible&&!e.gone?(e.legacy?e.fade??1:1):0}
 function reserve(a:FallAction){for(const e of entities){if(e.body||e.gone||e.legacy)continue;const source={...e.icon,x:e.icon.x+e.pose.x,y:e.icon.y+e.pose.y},area=h.launch(a,source,desktop,{x:source.x,y:source.y}).area,engine=world(area);const b=rectangle(source.x+source.width/2,source.y+source.height/2,source.width,source.height,{friction:.5,slop:.005,sleepThreshold:Infinity,frictionAir:1-Math.exp(-a.motion.drag/60),restitution:a.motion.restitution,collisionFilter:{category:1,mask:a.settleAtBottom?3:1}});Body.update(b,STEP,1,1);Sleeping.set(b,true);Composite.add(engine.world,b);e.body=b;e.engine=engine;e.area=area;e.action=a}}
 function activate(event:Event){const a=event.action as FallAction,e=entities.find(e=>e.icon.id===event.id);if(!e||e.gone||!visible||e.generation!==event.generation)return;sync(e,event.at);if(e.gone)return;const source={...e.icon,x:e.icon.x+e.pose.x,y:e.icon.y+e.pose.y};
 if(a.motion.preset==='legacy'||a.style==='dissolve'){remove(e);e.legacy={player:h.legacy([{...a,atMs:0,staggerMs:0,region:{x:0,y:0,width:1,height:1}}],{...desktop,icons:[source]}),at:event.at,origin:{...e.pose}};return}
 const launch=h.launch(a,source,desktop,event.center!),engine=world(launch.area);let b=e.body;
 if(!b){b=rectangle(source.x+source.width/2,source.y+source.height/2,source.width,source.height,{friction:.5,frictionStatic:.8,slop:.005,sleepThreshold:Infinity});Body.setAngle(b,e.pose.rotation*Math.PI/180);Composite.add(engine.world,b)}
 else if(e.engine!==engine){Composite.remove(e.engine!.world,b);Composite.add(engine.world,b)}
 if(b.isStatic)Body.setStatic(b,false);e.quiet=0;e.body=b;e.engine=engine;e.area=launch.area;e.action=a;e.legacy=undefined;b.collisionFilter={category:1,mask:a.settleAtBottom?3:1,group:0};b.frictionAir=1-Math.exp(-a.motion.drag/60);b.restitution=a.motion.restitution;
 Sleeping.set(b,false);Body.setVelocity(b,{x:b.velocity.x+launch.x*SCALE/60,y:b.velocity.y+launch.y*SCALE/60});const spin=(h.random(a.seed+61043,e.icon.id)<.5?-1:1)*(a.motion.spin*360+(a.style==='tumble'?240:0))*a.strength;Body.setAngularVelocity(b,b.angularVelocity+spin*Math.PI/180/60)
 }
 function events(ms:number){while(cursor<queue.length&&queue[cursor].at<=ms+1e-6){const event=queue[cursor++],a=event.action;if(event.id){activate(event);continue}if(a.kind==='show-desktop')shown=true;if(a.kind==='restore-windows')shown=false;if(a.kind==='hide-icons')visible=false;if(a.kind==='show-icons'){visible=true;for(const e of entities){remove(e);e.legacy=undefined;e.gone=false;e.generation++;Object.assign(e.pose,pose(e.icon))}}
 if(a.kind==='force-field'){compositing=true;reserve(fieldMaterial);continue}
 if(a.kind!=='icons-fall')continue;compositing=true;if(!visible)continue;for(const e of entities)sync(e,ms);
 // Reserve dormant entities before release. Contacts can wake them; activation adds momentum to their current position.
 if(a.motion.preset!=='legacy'&&a.style!=='dissolve')reserve(a)
const available=entities.filter(e=>!e.gone).map(e=>({...e.icon,x:e.icon.x+e.pose.x,y:e.icon.y+e.pose.y})),selected=h.select(a,{...desktop,icons:available}),center=h.center(a,desktop,selected);
 const added=selected.map((icon,i)=>{const e=entities.find(e=>e.icon.id===icon.id)!;e.generation++;return{at:event.at+i*a.staggerMs,order:event.order+1,action:a,id:icon.id,generation:e.generation,center}});queue.splice(cursor,0,...added);const rest=queue.splice(cursor).sort((a,b)=>a.at-b.at||a.order-b.order);queue.push(...rest)
 }}
 reset()
 return {reset,evaluate(ms){ms=Math.max(0,ms);if(ms<previous){reset();if(fields.length)reserve(fieldMaterial)}const target=Math.floor(ms/STEP+1e-7);events(tick*STEP);
 while(tick<target){
 // Include fractional boundary steps; a field starting mid-step cannot be skipped.
 const now=tick*STEP, activeFields=visible?fields.filter(f=>f.action.atMs<now+STEP&&f.action.atMs+f.action.durationMs>now):[]
 if(activeFields.length)reserve(fieldMaterial)
 if(activeFields.length)for(const e of entities){
   const b=e.body;if(!b||e.gone||b.isStatic)continue
   let ax=0,ay=0,damping=0
   for(const f of activeFields){const portion=(Math.min(now+STEP,f.action.atMs+f.action.durationMs)-Math.max(now,f.action.atMs))/STEP;fieldVector(f,b.position.x/SCALE,b.position.y/SCALE,vector);ax+=vector.x*portion;ay+=vector.y*portion;damping+=vector.damping*portion}
   if(Math.abs(ax)+Math.abs(ay)>1e-8&&b.isSleeping){Sleeping.set(b,false);e.quiet=0}
   if(b.isSleeping)continue
   const units=e.area!.height*SCALE/1e6
   b.force.x+=b.mass*ax*units;b.force.y+=b.mass*ay*units
   // Exponential drag expressed as force; stays stable when several attraction fields overlap.
   if(damping){const rate=(1-Math.exp(-damping*STEP/1000))/STEP;b.force.x-=b.mass*b.velocity.x/(1000/60)*rate;b.force.y-=b.mass*b.velocity.y/(1000/60)*rate}
 }
 const active=entities.filter(e=>e.body&&!e.body.isStatic&&!e.body.isSleeping);
 if(!active.length){const next=queue[cursor]?.at;const fieldBoundary=fields.some(f=>f.action.atMs>=tick*STEP&&f.action.atMs<(tick+1)*STEP);if(fieldBoundary){tick++;events(tick*STEP);continue}if(next===undefined||Math.ceil(next/STEP)>target){tick=target;break}tick=Math.max(tick+1,Math.floor(next/STEP));events(tick*STEP);continue}
 for(const e of active)e.body!.force.y+=e.body!.mass*e.action!.motion.gravity*e.area!.height*SCALE/1e6;
 const touching=new Set<number>();for(const engine of engines.values()){Engine.update(engine,STEP);for(const pair of engine.pairs.list)if(pair.isActive){touching.add(pair.bodyA.id);touching.add(pair.bodyB.id)}}
 // Per-body gravity is applied as a force, which deliberately wakes Matter's built-in sleep detector. Count supported rest after solving instead.
 for(const e of active){const b=e.body!;if((touching.has(b.id)&&b.speed<.008&&Math.abs(b.angularVelocity)<.01)||(e.action!.motion.gravity===0&&b.speed<.000001&&Math.abs(b.angularVelocity)<.000001))e.quiet=(e.quiet||0)+1;else e.quiet=0;if(e.quiet>=60)Sleeping.set(b,true)}

 tick++;for(const e of entities)sync(e,tick*STEP);events(tick*STEP)
 }
 for(const e of entities)sync(e,ms);previous=ms;return{compositing,desktopShown:shown,icons:entities.map(e=>e.pose)}
 }}
}
