import {z} from 'zod'
import type {AssistantMessage,AssistantQuestion,AssistantStep,AssistantTask} from './assistant.ts'
import type {ModelProfile} from './models.ts'
export const companionGame=z.object({id:z.string().uuid(),name:z.string().trim().min(1).max(60),aliases:z.array(z.string().trim().min(1).max(60)).max(12),steamAppId:z.string().regex(/^[1-9]\d{0,9}$/)}).strict()
export type CompanionGame=z.infer<typeof companionGame>
export const companionSettings=z.object({version:z.literal(1),revision:z.number().int().nonnegative(),modelId:z.string().min(1).max(80),speakReplies:z.boolean(),volume:z.number().int().min(0).max(100).default(80),desktopActions:z.boolean(),games:z.array(companionGame).max(60)}).strict().superRefine((v,c)=>{if(new Set(v.games.map(g=>g.id)).size!==v.games.length)c.addIssue({code:'custom',message:'游戏编号重复'})})
export type CompanionSettings=z.infer<typeof companionSettings>
export type VoiceStatus={phase:'missing'|'installing'|'ready'|'failed';stage:string;completedBytes:number;totalBytes:number;referenceReady:boolean;error?:string}
export type CompanionState={phase:'idle'|'thinking'|'synthesizing'|'speaking'|'transcribing'|'waiting-user'|'failed';messages:AssistantMessage[];steps:AssistantStep[];questions:AssistantQuestion[];task?:AssistantTask;voice:VoiceStatus;speakReplies:boolean;volume:number;/** Microphone / speaker names from 设置 → 对话与语音 (empty = system default). */devices?:{microphone:string;speaker:string};error?:string;speech?:{id:string;url:string;target:'main'|'orb'}}
export const companionCommand=z.discriminatedUnion('type',[
 z.object({type:z.literal('status')}).strict(),
 z.object({type:z.literal('send'),requestId:z.string().uuid(),text:z.string().trim().min(1).max(4000)}).strict(),
 z.object({type:z.literal('cancel')}).strict(),
 z.object({type:z.literal('clear-history')}).strict(),
 z.object({type:z.literal('answer'),requestId:z.string().uuid(),questionId:z.string().uuid(),text:z.string().trim().min(1).max(4000)}).strict(),
 z.object({type:z.literal('transcribe'),audio:z.string().min(44).max(2600000).regex(/^[A-Za-z0-9+/]+={0,2}$/)}).strict(),
 z.object({type:z.literal('playback'),id:z.string().uuid(),state:z.enum(['started','ended','failed','cancelled'])}).strict(),
 z.object({type:z.literal('settings')}).strict(),
 z.object({type:z.literal('volume'),volume:z.number().int().min(0).max(100)}).strict(),
 z.object({type:z.literal('configure'),settings:companionSettings}).strict(),
 z.object({type:z.literal('installed-games')}).strict(),
 z.object({type:z.literal('install-voice')}).strict(),
 z.object({type:z.literal('cancel-install')}).strict(),
 z.object({type:z.literal('voice-reference')}).strict(),
 z.object({type:z.literal('preview-voice')}).strict(),
 z.object({type:z.literal('new-conversation')}).strict()
])
export type CompanionCommand=z.infer<typeof companionCommand>
export const companionOrbCommands=new Set(['status','send','cancel','clear-history','answer','transcribe','playback'])
export type CompanionReply={ok:true;state:CompanionState;settings?:CompanionSettings;models?:ModelProfile[];games?:{name:string;steamAppId:string}[];text?:string}|{ok:false;error:string}
