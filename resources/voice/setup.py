"""Pinned private CPU speech environment. Public downloads only; never uploads audio."""
import argparse,concurrent.futures,hashlib,json,os,pathlib,shutil,subprocess,sys,threading,urllib.request
parser=argparse.ArgumentParser();parser.add_argument('--root',required=True);parser.add_argument('--manifest',required=True);args=parser.parse_args()
root=pathlib.Path(args.root).resolve();manifest=pathlib.Path(args.manifest).resolve();config=json.loads(manifest.read_text(encoding='utf-8'))
sys.stdout.reconfigure(encoding='utf-8');os.environ.update(HF_HUB_DISABLE_TELEMETRY='1',DO_NOT_TRACK='1');guard=threading.Lock()
def progress(stage,done=0,total=0):
 with guard:print(json.dumps(dict(stage=stage,completedBytes=done,totalBytes=total)),flush=True)
def digest(path):
 with path.open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()
def download(item,path,label):
 path.parent.mkdir(parents=True,exist_ok=True)
 if path.is_file() and path.stat().st_size==item['bytes'] and digest(path)==item['sha256']:return path
 parts=root/'download-parts'/item['sha256'];parts.mkdir(parents=True,exist_ok=True);size=16*1024*1024
 ranges=[(start,min(start+size,item['bytes'])-1) for start in range(0,item['bytes'],size)]
 def fetchpart(bounds):
  start,end=bounds;part=parts/str(start)
  if part.is_file() and part.stat().st_size==end-start+1:return part
  temp=part.with_suffix('.partial')
  for attempt in range(4):
   try:
    offset=temp.stat().st_size if temp.exists() else 0
    if offset>end-start+1:temp.unlink();offset=0
    current=start+offset
    if current>end:temp.replace(part);return part
    url=item['url']+('&' if '?' in item['url'] else '?')+'td_range='+str(current)+'&td_end='+str(end)
    request=urllib.request.Request(url,headers={'Range':f'bytes={current}-{end}','Accept-Encoding':'identity'})
    with urllib.request.urlopen(request,timeout=40) as response:
     if response.status!=206 or response.headers.get('Content-Range')!=f'bytes {current}-{end}/{item["bytes"]}':raise RuntimeError('模型断点响应无效')
     count=offset
     with temp.open('ab' if offset else 'wb') as output:
      while block:=response.read(1024*1024):
       count+=len(block)
       if count>end-start+1:raise RuntimeError('下载分片过大')
       output.write(block)
    if count!=end-start+1:raise RuntimeError('下载分片中断')
    temp.replace(part);return part
   except Exception:
    if attempt==3:raise
 with concurrent.futures.ThreadPoolExecutor(max_workers=6) as pool:
  futures=[pool.submit(fetchpart,bounds) for bounds in ranges]
  for f in concurrent.futures.as_completed(futures):
   f.result();done=sum((parts/str(a)).stat().st_size for a,b in ranges if (parts/str(a)).is_file());progress('下载本地语音：'+label,done,item['bytes'])
 partial=path.with_name(path.name+'.partial')
 with partial.open('wb') as output:
  for start,end in ranges:
   with (parts/str(start)).open('rb') as source:shutil.copyfileobj(source,output,1024*1024)
 if partial.stat().st_size!=item['bytes'] or digest(partial)!=item['sha256']:
  partial.unlink(missing_ok=True)
  for p in parts.iterdir():
   if p.is_file():p.unlink()
  raise RuntimeError('语音文件摘要校验失败：'+label)
 partial.replace(path)
 for p in parts.iterdir():
  if p.is_file():p.unlink()
 progress('已校验：'+label,item['bytes'],item['bytes']);return path
def pip(arguments):
 progress('安装本地语音组件')
 env=dict(os.environ,PIP_DISABLE_PIP_VERSION_CHECK='1',PYTHONNOUSERSITE='1')
 with (root/'installation.log').open('ab') as log:result=subprocess.run([sys.executable,'-I','-m','pip','install','--timeout','30','--retries','2','--no-warn-script-location',*arguments],stdout=log,stderr=log,env=env)
 if result.returncode:raise RuntimeError('语音组件安装失败，请查看本地安装日志')
jobs=[]
with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
 for m in config['models']:
  for f in m['files']:
   relative=pathlib.PurePosixPath(f['file']);assert not relative.is_absolute() and '..' not in relative.parts
   jobs.append(pool.submit(download,f,root/'models'/m['role']/relative,m['role']+'/'+f['file']))
 wheels=[download(f,root/'downloads'/f['file'],f['file']) for f in config['torchArtifacts']]
 pip([str(p) for p in wheels]);pip(config['packages']);pip([config['ttsPackage'],'--no-deps'])
 for job in jobs:job.result()
progress('验证离线语音组件')
import torch,torchaudio,soundfile,transformers
from qwen_tts import Qwen3TTSModel
from faster_whisper import WhisperModel
receipt=dict(version=1,manifestSha256=hashlib.sha256((json.dumps(config,ensure_ascii=False,indent=2)+'\n').encode('utf-8')).hexdigest(),python=sys.version.split()[0],torch=torch.__version__,device='cpu',stamps=[dict(file=str(p.relative_to(root)),bytes=p.stat().st_size,mtimeNs=p.stat().st_mtime_ns) for p in (root/'models').rglob('*') if p.is_file()])
(root/'installation.json').write_text(json.dumps(receipt,indent=2),encoding='utf-8');progress('本地语音已就绪')
