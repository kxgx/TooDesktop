import type {MusicFrame,MusicPulse} from '../contracts/index.ts'
const clamp=(n:number)=>Math.max(0,Math.min(1,n))
// Onsets come only from new captured sound; no tempo timer or synthetic beats.
export class MusicRhythm {
 private mean=.006;private previous=0;private last=-Infinity;private sequence=-1
 update(frame:MusicFrame,now:number):MusicPulse {
  if(frame.sequence<=this.sequence)return{sequence:frame.sequence,level:0,strength:0,playing:false}
  this.sequence=frame.sequence
  const energy=frame.external?frame.bass*.8+frame.rms*.2:0
  const flux=Math.max(0,energy-this.previous),threshold=Math.max(.0025,this.mean*.24)
  const onset=energy>.003&&flux>threshold&&energy>this.mean*1.12&&now-this.last>170
  const strength=onset?clamp(.3+flux/Math.max(.008,this.mean*2)):0
  if(onset)this.last=now
  this.mean=Math.max(.001,this.mean*.96+energy*.04);this.previous=energy
  return {sequence:frame.sequence,level:frame.external?clamp(Math.sqrt(frame.rms)*2.1):0,strength,playing:frame.external&&(frame.peak>.001||frame.rms>.0003)}
 }
}
/**
 * When to suggest music mode. 2026-11-12: the old rule (1.8 s of media / 5 s of any sound, re-armed after
 * 12 s of silence) prompted on every song, game or video. Now: only real music from a media session that keeps
 * playing for 20 s; "暂不" silences it for 2 hours, an ignored prompt for 30 minutes.
 */
export class MusicInvitation {
 static readonly sustainMs=20000
 static readonly dismissMs=2*60*60*1000
 static readonly ignoredMs=30*60*1000
 static readonly shownMs=45000
 private began:number|undefined;private silent:number|undefined;private visible=false;private shownAt:number|undefined;private quietUntil=0
 update(frame:MusicFrame,now:number,available:boolean){
  const music=frame.external&&frame.mediaMusic&&(frame.peak>.002||frame.rms>.0005)
  if(this.visible&&this.shownAt!==undefined&&now-this.shownAt>MusicInvitation.shownMs){this.visible=false;this.quietUntil=now+MusicInvitation.ignoredMs}
  if(!music){this.silent??=now;if(now-this.silent>4000){this.began=undefined;this.visible=false}return this.visible&&available}
  this.silent=undefined;this.began??=now
  if(!available||now<this.quietUntil)this.visible=false
  else if(!this.visible&&now-this.began>=MusicInvitation.sustainMs){this.visible=true;this.shownAt=now}
  return this.visible
 }
 dismiss(now=Date.now()){this.visible=false;this.quietUntil=now+MusicInvitation.dismissMs}
}
