import {spawn,execFile,type ChildProcessWithoutNullStreams} from 'node:child_process'
import {createHash,randomUUID} from 'node:crypto'
import {existsSync,mkdirSync,readFileSync,statSync,appendFileSync,createReadStream} from 'node:fs'
import {writeFile,readFile,rm} from 'node:fs/promises'
import {join,basename} from 'node:path'
import {createInterface} from 'node:readline'
import extractZip from 'extract-zip'
import {downloadExact} from './download.ts'
import type {VoiceStatus} from '../contracts/companion.ts'
import catalog from '../../config/voice-runtime.json' with {type:'json'}

export function validateVoiceRecording(bytes:Buffer){
 if(bytes.length<44||bytes.length>1920044||bytes.toString('ascii',0,4)!=='RIFF'||bytes.toString('ascii',8,12)!=='WAVE'||bytes.toString('ascii',12,16)!=='fmt '||bytes.readUInt32LE(16)!==16||bytes.readUInt16LE(20)!==1||bytes.readUInt16LE(22)!==1||bytes.readUInt32LE(24)!==16000||bytes.readUInt32LE(28)!==32000||bytes.readUInt16LE(32)!==2||bytes.readUInt16LE(34)!==16||bytes.toString('ascii',36,40)!=='data'||bytes.readUInt32LE(40)!==bytes.length-44||bytes.readUInt32LE(4)!==bytes.length-8)throw Error('录音格式无效，请重新录制')
}
type Options={root:string;resources:string;fetch?:typeof fetch;changed():void;report(error:unknown):void}
export class LocalVoice{
 private value:VoiceStatus={phase:'missing',stage:'尚未安装本地语音',completedBytes:0,totalBytes:0,referenceReady:false}
 private child?:ChildProcessWithoutNullStreams;private ready?:Promise<void>;private rejectReady?:(error:Error)=>void;private pending=new Map<string,{resolve(v:any):void;reject(e:Error):void}>();private installation?:Promise<void>;private installing?:AbortController;private closed=false
 private get python(){return join(this.o.root,'python/python.exe')}
 constructor(private o:Options){mkdirSync(o.root,{recursive:true});this.value.referenceReady=existsSync(join(o.resources,'reference.wav'));const receipt=join(o.root,'installation.json');if(existsSync(receipt)&&existsSync(this.python))try{const r=JSON.parse(readFileSync(receipt,'utf8')),digest=createHash('sha256').update(JSON.stringify(catalog,null,2)+'\n').digest('hex');if(r.manifestSha256===digest&&catalog.models.every(m=>m.files.every(f=>existsSync(join(o.root,'models',m.role,f.file))&&statSync(join(o.root,'models',m.role,f.file)).size===f.bytes)))this.value={...this.value,phase:'ready',stage:'本地语音已就绪'}}catch{/* Partial setup stays resumable. */}}
 snapshot(){
  const receipt=join(this.o.root,'installation.json')
  if(this.value.phase!=='ready'&&this.value.phase!=='installing'&&existsSync(receipt)&&existsSync(this.python))try{const r=JSON.parse(readFileSync(receipt,'utf8')),digest=createHash('sha256').update(JSON.stringify(catalog,null,2)+'\n').digest('hex');if(r.manifestSha256===digest&&catalog.models.every(m=>m.files.every(f=>{const p=join(this.o.root,'models',m.role,f.file);return existsSync(p)&&statSync(p).size===f.bytes})))this.value={...this.value,phase:'ready',stage:'本地语音已就绪',error:undefined}}catch{}
  return{...this.value}
 }
 private update(patch:Partial<VoiceStatus>){this.value={...this.value,...patch};this.o.changed()}
 async install(){
  if(this.installation)return this.installation
  if(this.closed)throw Error('语音服务正在退出')
  const controller=this.installing=new AbortController();this.update({phase:'installing',error:undefined,stage:'准备本地语音环境'})
  this.installation=(async()=>{try{
   // The private x64 Python speech process also runs under Windows ARM compatibility;
   // Electron, Pi Node and the desktop helper still use their native ARM64 binaries.
   if(process.platform!=='win32'||!['x64','arm64'].includes(process.arch))throw Error('此本地语音环境需要 Windows x64 或 ARM64')
   const download=async(item:typeof catalog.python)=>{const path=join(this.o.root,'downloads',item.file);await downloadExact(path,{urls:[item.url],bytes:item.bytes,sha256:item.sha256},p=>this.update({stage:'下载语音运行环境：'+p.file,completedBytes:p.completedBytes,totalBytes:p.totalBytes}),controller.signal,{fetch:this.o.fetch});return path}
   const archive=await download(catalog.python);controller.signal.throwIfAborted();await extractZip(archive,{dir:join(this.o.root,'python')});controller.signal.throwIfAborted()
   const pth=join(this.o.root,'python/python312._pth');await writeFile(pth,(await readFile(pth,'utf8')).replace('#import site','import site')+'\nLib/site-packages\n')
   const pip=await download(catalog.pip);await extractZip(pip,{dir:join(this.o.root,'python/Lib/site-packages')});controller.signal.throwIfAborted()
   const manifest=join(this.o.root,'manifest.json');await writeFile(manifest,JSON.stringify(catalog,null,2)+'\n')
   await this.processSetup(manifest,controller.signal)
   this.update({phase:'ready',stage:'本地语音已就绪',completedBytes:0,totalBytes:0,error:undefined})
  }catch(error){this.update({phase:controller.signal.aborted?'missing':'failed',stage:controller.signal.aborted?'已暂停，下载断点已保留':'本地语音准备失败',error:controller.signal.aborted?undefined:'语音安装未完成，请继续安装或复制诊断'});if(!controller.signal.aborted)this.o.report(error)}finally{this.installation=undefined;this.installing=undefined}})();return this.installation
 }
 private processSetup(manifest:string,signal:AbortSignal){return new Promise<void>((resolve,reject)=>{
  const child=spawn(this.python,['-I',join(this.o.resources,'setup.py'),'--root',this.o.root,'--manifest',manifest],{windowsHide:true,stdio:['ignore','pipe','pipe'],env:{...process.env,PYTHONNOUSERSITE:'1',PIP_DISABLE_PIP_VERSION_CHECK:'1'}})
  const abort=()=>{if(child.pid)execFile('taskkill.exe',['/PID',String(child.pid),'/T','/F'],{windowsHide:true},()=>{})};signal.addEventListener('abort',abort,{once:true})
  const lines=createInterface({input:child.stdout});lines.on('line',line=>{try{const p=JSON.parse(line);if(typeof p.stage==='string')this.update({stage:p.stage.slice(0,200),completedBytes:Number(p.completedBytes)||0,totalBytes:Number(p.totalBytes)||0})}catch{}})
  child.stderr.on('data',b=>appendFileSync(join(this.o.root,'setup-worker.log'),b));child.once('error',reject);child.once('exit',code=>{signal.removeEventListener('abort',abort);lines.close();signal.aborted?reject(signal.reason):code===0?resolve():reject(Error('语音安装组件退出：'+code))})
 })}
 async cancelInstall(){this.installing?.abort(new DOMException('已暂停','AbortError'));await this.installation}
 private async start(){
  if(this.value.phase!=='ready')throw Error('请先在设置中完成本地语音安装')
  if(this.child&&this.ready)return this.ready
  const child=this.child=spawn(this.python,['-I',join(this.o.resources,'worker.py'),'--root',this.o.root,'--reference',this.o.resources],{windowsHide:true,stdio:['pipe','pipe','pipe'],env:{...process.env,PYTHONNOUSERSITE:'1',HF_HUB_OFFLINE:'1',TRANSFORMERS_OFFLINE:'1',HF_HUB_DISABLE_TELEMETRY:'1'}})
  this.ready=new Promise<void>((resolve,reject)=>{
   this.rejectReady=reject
   const lines=createInterface({input:child.stdout});lines.on('line',line=>{try{const result=JSON.parse(line);if(result.ready){resolve();return}const job=this.pending.get(result.id);if(result.stage)return;if(job){this.pending.delete(result.id);result.ok?job.resolve(result):job.reject(Error(result.error||'本地语音处理失败'))}}catch{}})
   child.stderr.on('data',b=>appendFileSync(join(this.o.root,'worker.log'),b))
   const failed=(error:Error)=>{if(this.child!==child)return;this.child=undefined;this.ready=undefined;for(const p of this.pending.values())p.reject(error);this.pending.clear();reject(error);lines.close()}
   child.once('error',failed);child.once('exit',()=>failed(Error('本地语音组件已停止，请重试')))
  });return this.ready
 }
 private async run(op:'synthesize'|'transcribe'|'enroll',data:Record<string,unknown>,id=randomUUID(),signal?:AbortSignal):Promise<any>{await this.start();signal?.throwIfAborted();return new Promise((resolve,reject)=>{const abort=()=>{this.pending.delete(id);reject(new DOMException('已取消','AbortError'));this.stop()};signal?.addEventListener('abort',abort,{once:true});this.pending.set(id,{resolve:v=>{signal?.removeEventListener('abort',abort);resolve(v)},reject:e=>{signal?.removeEventListener('abort',abort);reject(e)}});this.child!.stdin.write(JSON.stringify({id,op,...data})+'\n')})}
 async transcribe(bytes:Buffer,signal:AbortSignal){validateVoiceRecording(bytes);const id=randomUUID(),path=join(this.o.root,'recordings',id+'.wav');mkdirSync(join(this.o.root,'recordings'),{recursive:true});await writeFile(path,bytes);try{return(await this.run('transcribe',{},id,signal)).text as string}finally{await rm(path,{force:true})}}
 async synthesize(text:string,signal:AbortSignal){const result=await this.run('synthesize',{text},undefined,signal);return{id:result.speechId as string,url:'too-voice://speech/'+result.speechId+'.wav'}}
 async enroll(source:string){const bytes=await readFile(source);if(bytes.length>12*1024*1024||bytes.toString('ascii',0,4)!=='RIFF'||bytes.toString('ascii',8,12)!=='WAVE')throw Error('请选择3至30秒、12MB以内的 WAV 文件');const id=randomUUID(),folder=join(this.o.root,'enrollments'),path=join(folder,id+'.wav');mkdirSync(folder,{recursive:true});await writeFile(path,bytes);try{return await this.run('enroll',{},id)}catch(error){await rm(path,{force:true});throw error}}
 speechPath(url:string){const u=new URL(url),match=/^\/([a-f0-9-]{36})\.wav$/.exec(u.pathname);if(u.protocol!=='too-voice:'||u.hostname!=='speech'||!match||u.search||u.hash)throw Error('无效语音地址');const path=join(this.o.root,'speech',match[1]+'.wav');if(!existsSync(path))throw Error('语音已失效');return path}
 stop(){const child=this.child;this.child=undefined;this.ready=undefined;this.rejectReady?.(new DOMException('已取消','AbortError'));this.rejectReady=undefined;for(const p of this.pending.values())p.reject(new DOMException('已取消','AbortError'));this.pending.clear();child?.kill()}
 async close(){this.closed=true;await this.cancelInstall();this.stop()}
}
