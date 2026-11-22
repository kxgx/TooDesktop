import {readFileSync,existsSync,readdirSync} from 'node:fs'
import {join} from 'node:path'
import {execFile} from 'node:child_process'
import type {CompanionGame} from '../contracts/companion.ts'

export function steamGameUrl(game:CompanionGame){if(!/^[1-9]\d{0,9}$/.test(game.steamAppId))throw Error('Steam 游戏编号无效');return 'steam://rungameid/'+game.steamAppId}
export async function installedSteamGames():Promise<{name:string;steamAppId:string}[]>{
 const local=(p:string)=>/^[A-Za-z]:[\\/]/.test(p)&&!p.includes('\0')
 const paths=new Set(['C:/Program Files (x86)/Steam','C:/Program Files/Steam'])
 if(process.platform==='win32')for(const key of ['HKCU\\Software\\Valve\\Steam','HKLM\\SOFTWARE\\WOW6432Node\\Valve\\Steam']){
  const result=await new Promise<string>(resolve=>execFile('reg.exe',['query',key],{windowsHide:true,timeout:5000},(_e,out)=>resolve(out||'')))
  for(const match of result.matchAll(/(?:SteamPath|InstallPath)\s+REG_SZ\s+([^\r\n]+)/g)){const p=match[1].trim();if(local(p))paths.add(p)}
 }
 for(const root of [...paths]){const file=join(root,'steamapps/libraryfolders.vdf');if(!existsSync(file))continue;for(const m of readFileSync(file,'utf8').matchAll(/"path"\s+"((?:\\.|[^"\\])*)"/g)){const p=m[1].replaceAll('\\\\','\\');if(local(p))paths.add(p)}}
 const games=new Map<string,{name:string;steamAppId:string}>()
 for(const root of paths){const folder=join(root,'steamapps');if(!existsSync(folder))continue;for(const file of readdirSync(folder).filter(f=>/^appmanifest_\d+\.acf$/.test(f))){
  try{const text=readFileSync(join(folder,file),'utf8'),id=/"appid"\s+"(\d+)"/.exec(text)?.[1],name=/"name"\s+"([^"\r\n]+)"/.exec(text)?.[1];if(id&&name&&/^[1-9]\d{0,9}$/.test(id))games.set(id,{name,steamAppId:id})}catch{/* One removed Steam library must not hide other installed games. */}
 }}
 return [...games.values()].sort((a,b)=>a.name.localeCompare(b.name,'zh-CN'))
}
export class GameLauncher{
 constructor(private games:()=>CompanionGame[],private open:(url:string)=>Promise<void>){}
 list(){return this.games().map(({id,name,aliases})=>({id,name,aliases}))}
 async launch(id:string,signal?:AbortSignal){signal?.throwIfAborted();const game=this.games().find(g=>g.id===id);if(!game)throw Error('游戏不在你的配置名单中，请先在设置添加');await this.open(steamGameUrl(game));return {text:'已向 Steam 发送启动“'+game.name+'”的请求；是否进入游戏以 Steam 实际状态为准。'}}
}
