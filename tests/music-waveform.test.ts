import {expect,it} from 'vitest'
import {MusicWaveform,musicWaveformBars,musicWaveformRect} from '../packages/core/music-waveform.ts'

it('shows only captured volume history, mirrors it, and returns exactly to silence',()=>{
  const w=new MusicWaveform()
  for(let i=0;i<90;i++)expect([...w.step({sequence:i,level:0,strength:1,playing:true},1/60)].every(n=>n===0)).toBe(true)
  let levels:Float32Array=new Float32Array(musicWaveformBars)
  for(let i=0;i<90;i++)levels=w.step({sequence:90+i,level:i%5*.2,strength:0,playing:true},1/60)
  expect(Math.max(...levels)).toBeGreaterThan(.2)
  for(let i=0;i<levels.length;i++)expect(levels[i]).toBeCloseTo(levels[levels.length-1-i],6)
  for(let i=0;i<180;i++)levels=w.step({sequence:200+i,level:1,strength:1,playing:false},1/60)
  expect([...levels].every(n=>n===0)).toBe(true)
})

it('does not turn repeated renderer frames into additional captured samples',()=>{
  const w=new MusicWaveform()
  let levels=w.step({sequence:1,level:1,strength:0,playing:true},1/60)
  for(let i=0;i<120;i++)levels=w.step({sequence:1,level:1,strength:0,playing:true},1/60)
  expect([...levels].filter(n=>n>0)).toHaveLength(1)
})

it('keeps quiet playback visible with bounded gain without inventing output for zero volume',()=>{
  const w=new MusicWaveform()
  let levels=w.step({sequence:1,level:.04,strength:0,playing:true},1/60)
  for(let i=0;i<90;i++)levels=w.step({sequence:2+i,level:.04,strength:0,playing:true},1/60)
  expect(Math.max(...levels)).toBeGreaterThan(.5)
  expect(Math.max(...levels)).toBeLessThanOrEqual(.91)
  for(let i=0;i<180;i++)levels=w.step({sequence:100+i,level:0,strength:0,playing:true},1/60)
  expect([...levels].every(n=>n===0)).toBe(true)
})

it('places the strip above a bottom taskbar and inside a side taskbar work area on negative-origin screens',()=>{
  const target={x:-2560,y:-200,width:2560,height:1440},bounds={x:-2560,y:-200}
  for(const workArea of [{x:-2560,y:-200,width:2560,height:1380},{x:-2490,y:-200,width:2490,height:1440}]){
    const r=musicWaveformRect(target,bounds,[{bounds:target,workArea}])
    expect(r.x+bounds.x).toBeGreaterThan(workArea.x)
    expect(r.x+r.width+bounds.x).toBeLessThan(workArea.x+workArea.width)
    expect(r.y+r.height+bounds.y).toBeLessThan(workArea.y+workArea.height)
    expect(r.y+bounds.y).toBeGreaterThanOrEqual(workArea.y)
  }
})
