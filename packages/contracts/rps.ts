import {z} from 'zod'
import type {Asset} from './index.ts'
export const rpsMoveSchema=z.enum(['rock','scissors','paper'])
export type RpsMove=z.infer<typeof rpsMoveSchema>
export type RpsOutcome='win'|'lose'|'tie'
export const rpsClips=['idle','rock-win','rock-lose','rock-tie','scissors-win','scissors-lose','scissors-tie','paper-win','paper-lose','paper-tie'] as const
export type RpsClip=typeof rpsClips[number]
export type RpsSubtitleCue={startMs:number;endMs:number;text:string}
export type RpsMedia=Asset&{outfitId:string;entryMs:number;idleMs:number;subtitles:RpsSubtitleCue[]}
export type RpsState={available:boolean;phase:'idle'|'preparing'|'choosing'|'playing'|'result'|'stopping'|'failed';sessionId:string|null;roundId:string|null;round:number;score:{player:number;tuling:number;ties:number};outfitId?:string;outfitName?:string;player?:RpsMove;opponent?:RpsMove;outcome?:RpsOutcome;clip:RpsClip;error?:string}
export type RpsPresentation={displayId:string;state:RpsState;media:RpsMedia[];volume:number}
export const rpsCommands=[
 z.object({type:z.literal('rps.status')}).strict(),
 z.object({type:z.literal('rps.start')}).strict(),
 z.object({type:z.literal('rps.choose'),sessionId:z.string().uuid(),roundId:z.string().uuid(),move:rpsMoveSchema}).strict(),
 z.object({type:z.literal('rps.complete'),sessionId:z.string().uuid(),roundId:z.string().uuid()}).strict(),
 z.object({type:z.literal('rps.again'),sessionId:z.string().uuid(),roundId:z.string().uuid()}).strict(),
 z.object({type:z.literal('rps.stop'),sessionId:z.string().uuid()}).strict()
] as const
export const rpsSurfaceRequests:ReadonlySet<string>=new Set(['rps.status','rps.choose','rps.complete','rps.again','rps.stop','app.copy-diagnostics'])
