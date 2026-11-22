import {readFileSync,readdirSync} from 'node:fs'
import {join} from 'node:path'
import {createHash} from 'node:crypto'
export function checkRpsContent(directory){
 const c=JSON.parse(readFileSync(join(directory,'catalog.json'),'utf8')),keys=['idle','rock-win','rock-lose','rock-tie','scissors-win','scissors-lose','scissors-tie','paper-win','paper-lose','paper-tie']
 const outfits=['original-4k-v1','shirt-v1','academy-v1','forest-v1','retro-v1','winter-v1','festival-v1','fairy-v1','badminton-v1','chef-v1','equestrian-v1','chess-v1','neko-v1','rabbit-v1']
 if(c.version!==2||c.template!==false||!Number.isInteger(c.revision)||c.media.length!==140||new Set(c.media.map(m=>m.id)).size!==140||new Set(c.media.map(m=>m.file)).size!==140||c.media.some(m=>!outfits.includes(m.outfitId)||!keys.includes(m.key)||m.file!==m.outfitId+'/'+m.key+'.mp4'))throw Error('猜拳视频目录无效')
 for(const id of outfits){const group=c.media.filter(m=>m.outfitId===id),idle=group.find(m=>m.key==='idle');if(group.length!==10||new Set(group.map(m=>m.key)).size!==10||!idle||group.some(m=>!Number.isInteger(m.durationMs)||m.durationMs<=0||!Number.isInteger(m.entryMs)||m.entryMs<0||m.entryMs>=m.durationMs||!Number.isInteger(m.idleMs)||m.idleMs<0||m.idleMs>=idle.durationMs))throw Error('猜拳装扮视频不完整：'+id)}
 for(const m of c.media){if(!Array.isArray(m.subtitles)||m.key==='idle'&&m.subtitles.length||m.key!=='idle'&&!m.subtitles.length||m.subtitles.some((s,i)=>!Number.isInteger(s.startMs)||!Number.isInteger(s.endMs)||s.startMs<0||s.startMs>=s.endMs||s.endMs>m.durationMs||typeof s.text!=='string'||!s.text.trim()||s.text.length>80||i>0&&s.startMs<m.subtitles[i-1].endMs))throw Error('猜拳字幕时间轴无效：'+m.file)}
 const files=readdirSync(directory,{recursive:true}).map(f=>f.replaceAll('\\','/')).filter(f=>/\.(mp4|webm|mov|zip|svg)$/i.test(f));if(files.length!==140||files.some(f=>!c.media.some(m=>m.file===f)))throw Error('猜拳目录含未批准媒体')
 for(const m of c.media){const bytes=readFileSync(join(directory,m.file));if(bytes.length!==m.bytes||createHash('sha256').update(bytes).digest('hex')!==m.sha256)throw Error('猜拳视频校验失败：'+m.file)}
 return{outfits:14,videos:140,tieVideos:42,template:false}
}
