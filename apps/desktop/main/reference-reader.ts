import { readPicture } from './image-decode.ts'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { existsSync } from 'node:fs'
import type { ReferenceReader } from '../../../packages/generation/preparation.ts'
const run = promisify(execFile)
const inspect = `import av,base64,io,json,sys
path,kind=sys.argv[1:]
with av.open(path) as c:
 duration=float(c.duration/av.time_base) if c.duration else 0
 if kind=='audio':
  print(json.dumps({'images':[],'description':'Audio reference, duration %.3f seconds. Content has not been transcribed or listened to.'%duration}))
 else:
  s=c.streams.video[0]
  if not duration and s.duration: duration=float(s.duration*s.time_base)
  images=[];times=[]
  for fraction in [0,.2,.4,.6,.8,.98]:
   t=max(0,duration*fraction)
   c.seek(int(t/float(s.time_base)),stream=s,backward=True)
   chosen=None
   for frame in c.decode(s):
    chosen=frame
    if frame.time is None or frame.time>=t: break
   if chosen is None: continue
   im=chosen.to_image();im.thumbnail((768,768));b=io.BytesIO();im.convert('RGB').save(b,format='JPEG',quality=85)
   images.append(base64.b64encode(b.getvalue()).decode());times.append(round(chosen.time or t,3))
  if not images: raise RuntimeError('No decodable reference video frames')
  print(json.dumps({'images':images,'description':'Ordered video frames at seconds '+str(times)+'. Total duration '+str(duration)+'. Frames show visual motion only; synchronized audio is not analyzed.'}))`
export function createReferenceReader(pythonPath: string): ReferenceReader {
  return async (reference, signal) => {
    signal.throwIfAborted()
    if (reference.kind === 'image') {
      const image = await readPicture(reference.path).catch(() => { throw new Error('参考图片无法解码') })
      const size=image.getSize(), scale=Math.min(1,1280/Math.max(size.width,size.height))
      const resized=scale<1?image.resize({width:Math.round(size.width*scale),height:Math.round(size.height*scale),quality:'best'}):image
      return {images:[resized.toJPEG(90).toString('base64')],description:`Original image ${size.width} × ${size.height}; supplied image preserves its full composition.`}
    }
    if (!existsSync(pythonPath)) throw new Error('视频参考理解需要先安装本地 H3 引擎')
    const {stdout}=await run(pythonPath,['-s','-c',inspect,reference.path,reference.kind],{windowsHide:true,signal,timeout:60000,maxBuffer:16*1024*1024})
    signal.throwIfAborted()
    const result=JSON.parse(stdout)
    if(!Array.isArray(result.images)||result.images.length>6||result.images.some((image:unknown)=>typeof image!=='string')||typeof result.description!=='string')throw new Error('参考素材解析结果无效')
    return result
  }
}
