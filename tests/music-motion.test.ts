import {expect,it} from 'vitest'
import {MusicDance,musicAnchors,musicPose,type MusicPose} from '../packages/core/music-motion.ts'
import type {MusicPulse} from '../packages/contracts/index.ts'
const pulse=(sequence:number,strength=0,level=.25):MusicPulse=>({sequence,strength,level,playing:true})

it('moves every tightly packed icon vertically including the top row, without sideways wobble',()=>{
  const icons=Array.from({length:60},(_,i)=>({x:Math.floor(i/12)*80,y:(i%12)*80,width:80,height:80}))
  const anchors=musicAnchors(icons,{x:0,y:0},[{x:0,y:0,width:1920,height:1080}])
  const dance=new MusicDance(),maximum=icons.map(()=>0)
  for(let frame=0;frame<240;frame++){
    const motion=dance.step(pulse(frame),1/60)
    anchors.forEach((a,i)=>{const p=musicPose(a,motion);expect(p.x).toBe(0);expect(p.rotation).toBe(0);maximum[i]=Math.max(maximum[i],Math.abs(p.y))})
  }
  expect(maximum.every(distance=>distance>8)).toBe(true)
})

it('keeps stretched images inside negative-origin screens, labels unscaled and unselected screens still',()=>{
  const target={x:-1280,y:-200,width:1280,height:960}
  const icons=[{x:0,y:0,width:80,height:80},{x:1200,y:880,width:80,height:80},{x:1400,y:0,width:80,height:80}]
  const anchors=musicAnchors(icons,{x:-1280,y:-200},[target]),dance=new MusicDance()
  for(let frame=0;frame<240;frame++){
    const motion=dance.step(pulse(frame,frame%30===0?1:0),1/60)
    for(const a of anchors.slice(0,2)){
      const p=musicPose(a,motion),image=48,cx=a.x+a.width/2
      expect(cx-image*p.scaleX/2).toBeGreaterThanOrEqual(target.x-.001)
      expect(cx+image*p.scaleX/2).toBeLessThanOrEqual(target.x+target.width+.001)
      expect(a.y+p.y+image-image*p.scaleY).toBeGreaterThanOrEqual(target.y-.001)
      expect(a.y+p.y+a.height).toBeLessThanOrEqual(target.y+target.height+.001)
    }
    expect(musicPose(anchors[2],motion)).toEqual({x:0,y:0,rotation:0,scaleX:1,scaleY:1})
  }
})

it('settles all visual anchors exactly when playback is silent and does not animate without captured sound',()=>{
  const dance=new MusicDance(),anchor=musicAnchors([{x:80,y:80,width:80,height:80}],{x:0,y:0},[{x:0,y:0,width:800,height:600}])[0]
  for(let i=0;i<60;i++)dance.step(pulse(i,i%30===0?1:0),1/60)
  let motion=dance.step({sequence:61,level:.8,strength:1,playing:false},1/60)
  for(let i=0;i<240;i++)motion=dance.step({sequence:62+i,level:.8,strength:1,playing:false},1/60)
  expect(musicPose(anchor,motion)).toEqual({x:0,y:0,rotation:0,scaleX:1,scaleY:1})
  const silent=new MusicDance()
  for(let i=0;i<240;i++)expect(silent.step(pulse(i,0,0),1/60).amount).toBe(0)
})

it('stretches on takeoff, squashes on landing and keeps rows moving together',()=>{
  const dance=new MusicDance(),anchors=musicAnchors([{x:20,y:20,width:80,height:80,imageSize:48},{x:20,y:100,width:80,height:80,imageSize:48}],{x:0,y:0},[{x:0,y:0,width:800,height:600}])
  let stretch=1,squash=1
  for(let i=0;i<90;i++){
    const motion=dance.step(pulse(i,i===1?1:0),1/60),poses=anchors.map(a=>musicPose(a,motion))
    expect(poses[0].y).toBe(poses[1].y)
    stretch=Math.max(stretch,poses[0].scaleY);squash=Math.min(squash,poses[0].scaleY)
  }
  expect(stretch).toBeGreaterThan(1.08)
  expect(squash).toBeLessThan(.98)
})

it('produces a visible jump and strong jelly deformation on the real desktop row geometry',()=>{
  const icons=Array.from({length:42},(_,i)=>({x:Math.floor(i/14)*99,y:2+(i%14)*99,width:99,height:84,imageSize:48}))
  const anchors=musicAnchors(icons,{x:0,y:0},[{x:0,y:0,width:2560,height:1392}]),dance=new MusicDance()
  let low=Infinity,high=-Infinity,stretch=1,squash=1
  for(let i=0;i<240;i++){
    const beat=i%30===0,motion=dance.step(pulse(i,beat?.9:0,beat?.4:.06),1/60),pose=musicPose(anchors[0],motion)
    low=Math.min(low,pose.y);high=Math.max(high,pose.y);stretch=Math.max(stretch,pose.scaleY);squash=Math.min(squash,pose.scaleY)
  }
  expect(high-low).toBeGreaterThan(30)
  expect(stretch).toBeGreaterThan(1.35)
  expect(squash).toBeLessThan(.8)
})

it('smooths real 30Hz audio changes without losing the large jump or popping the image shape',()=>{
  const anchor=musicAnchors(Array.from({length:14},(_,i)=>({x:0,y:2+i*99,width:99,height:84,imageSize:48})),{x:0,y:0},[{x:0,y:0,width:2560,height:1392}])[0]
  const dance=new MusicDance(),poses:MusicPose[]=[]
  for(let i=0;i<360;i++){
    const sequence=Math.floor(i/2),beat=sequence%15===0
    poses.push(musicPose(anchor,dance.step(pulse(sequence,beat?1:0,beat?.4:.06),1/60)))
  }
  const jumps=poses.slice(1).map((p,i)=>Math.abs(p.y-poses[i].y)),shapes=poses.slice(1).map((p,i)=>Math.abs(p.scaleY-poses[i].scaleY))
  expect(Math.max(...jumps)).toBeLessThan(7)
  expect(Math.max(...shapes)).toBeLessThan(.13)
  expect(Math.max(...poses.map(p=>p.y))-Math.min(...poses.map(p=>p.y))).toBeGreaterThan(30)
})

it('keeps a comparable rhythm at 60, 120 and 144Hz and on uneven display frames',()=>{
  const anchor=musicAnchors([{x:40,y:40,width:99,height:84,imageSize:48}],{x:0,y:0},[{x:0,y:0,width:2560,height:1392}])[0]
  function sample(intervals:number[]){
    const dance=new MusicDance(),result=[];let time=0,index=0,next=.25
    while(time<4){const dt=Math.min(intervals[index++%intervals.length],next-time),sequence=Math.floor((time+1e-7)*30),beat=sequence%15===0;const pose=musicPose(anchor,dance.step(pulse(sequence,beat?.9:0,beat?.4:.06),dt));time+=dt;if(time>=next-1e-7){result.push(pose);next+=.25}}
    return result
  }
  const baseline=sample([1/60])
  for(const intervals of [[1/120],[1/144],[.009,.023,.015,.019]]){
    const actual=sample(intervals)
    actual.forEach((p,i)=>{expect(Math.abs(p.y-baseline[i].y)).toBeLessThan(7);expect(Math.abs(p.scaleY-baseline[i].scaleY)).toBeLessThan(.07)})
  }
})
