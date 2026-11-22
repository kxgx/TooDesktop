import {readFileSync,readdirSync} from 'node:fs'
import {join} from 'node:path'
import {createHash} from 'node:crypto'
export function checkBuiltinContent(directory,musicDirectory){
 const c=JSON.parse(readFileSync(join(directory,'catalog.json'),'utf8')),music=JSON.parse(readFileSync(join(musicDirectory,'catalog.json'),'utf8'))
 if(c.version!==2||c.outfits.length!==14||c.media.length!==98||c.events.length!==42)throw Error('最终视频目录不完整')
 const expected=new Set(c.media.map(m=>m.file)),present=readdirSync(directory).filter(f=>/\.(mp4|webm|mov|zip)$/i.test(f))
 if(expected.size!==98||present.length!==98||present.some(f=>!expected.has(f)))throw Error('发行目录包含未批准或旧视频')
 for(const o of c.outfits){const media=c.media.filter(m=>m.outfitId===o.id);if(media.length!==7||new Set(media.map(m=>m.kind)).size!==7)throw Error('装扮最终视频不完整：'+o.name)}
 for(const m of c.media){const bytes=readFileSync(join(directory,m.file));if(bytes.length!==m.bytes||createHash('sha256').update(bytes).digest('hex')!==m.sha256)throw Error('最终视频发行校验失败：'+m.name)}
 if(music.version!==2||music.release!==c.release||music.videos.length!==14||readdirSync(musicDirectory).some(f=>/\.(mp4|webm|mov)$/i.test(f)))throw Error('音乐视频必须引用本次最终目录')
 for(const v of music.videos)if(!c.media.some(m=>m.id===v.mediaId&&m.outfitId===v.outfitId&&m.kind==='dj'&&m.sha256===v.sha256))throw Error('音乐视频发行绑定无效')
 return{release:c.release,media:98,daily:42,events:42,music:14,bytes:c.media.reduce((n,m)=>n+m.bytes,0)}
}
