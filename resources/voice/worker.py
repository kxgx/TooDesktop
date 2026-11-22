"""Private offline CPU ASR / cloned speech. Input and output paths stay under main-owned roots."""
import argparse,json,os,pathlib,sys,traceback,uuid,wave
parser=argparse.ArgumentParser();parser.add_argument('--root',required=True);parser.add_argument('--reference',required=True);args=parser.parse_args()
root=pathlib.Path(args.root).resolve();reference=pathlib.Path(args.reference).resolve()
os.environ.update(HF_HUB_OFFLINE='1',TRANSFORMERS_OFFLINE='1',HF_HUB_DISABLE_TELEMETRY='1',DO_NOT_TRACK='1',TOKENIZERS_PARALLELISM='false')
sys.stdin.reconfigure(encoding='utf-8',errors='strict');sys.stdout.reconfigure(encoding='utf-8');sys.stderr.reconfigure(encoding='utf-8');wire=sys.stdout;sys.stdout=sys.stderr
import numpy as np
import soundfile as sf
asr=None;tts=None;prompt=None;promptKey=None
def send(value):wire.write(json.dumps(value,ensure_ascii=False)+'\n');wire.flush()
def stage(id,text):send(dict(id=id,stage=text))
def inside(folder,id):
 uuid.UUID(id);p=root/folder/(id+'.wav');p.parent.mkdir(parents=True,exist_ok=True);return p
def recognize(path,id):
 global asr
 from faster_whisper import WhisperModel
 stage(id,'正在识别你说的话')
 if asr is None:asr=WhisperModel(str(root/'models/asr'),device='cpu',compute_type='int8',cpu_threads=4,local_files_only=True)
 audio,sr=sf.read(path,dtype='float32');audio=audio.mean(axis=1) if audio.ndim>1 else audio
 if len(audio)/sr>30 or len(audio)/sr<.25:raise ValueError('请录制30秒以内的语音')
 if float(np.sqrt(np.mean(audio*audio)))<.002:return ''
 if sr!=16000:
  import librosa
  audio=librosa.resample(audio,orig_sr=sr,target_sr=16000)
 segments,_=asr.transcribe(audio,language='zh',beam_size=4,condition_on_previous_text=False,vad_filter=True)
 return ''.join(s.text for s in segments if s.no_speech_prob<.7 and s.avg_logprob>-1.2).strip()
def work(request):
 global tts,prompt,promptKey
 id=str(uuid.UUID(request['id']));op=request['op']
 if op=='transcribe':
  path=inside('recordings',id)
  try:return dict(text=recognize(path,id))
  finally:path.unlink(missing_ok=True)
 if op=='enroll':
  path=inside('enrollments',id);audio,sr=sf.read(path,dtype='float32');audio=audio.mean(axis=1) if audio.ndim>1 else audio
  if not 3<=len(audio)/sr<=30:raise ValueError('音色参考需要3至30秒的单人清晰语音')
  text=recognize(path,id)
  if not text:raise ValueError('参考音频中没有识别到清晰的人声')
  pending=root/'custom-reference.json.partial';pending.write_text(json.dumps(dict(file=id+'.wav',text=text),ensure_ascii=False),encoding='utf-8');pending.replace(root/'custom-reference.json');prompt=None;promptKey=None
  return dict(text=text)
 if op!='synthesize':raise ValueError('未知语音操作')
 text=request['text'].strip()
 if not text or len(text)>1200:raise ValueError('朗读文本过长')
 stage(id,'图零零正在准备声音')
 if tts is None:
  import torch
  from qwen_tts import Qwen3TTSModel
  torch.set_num_threads(8)
  tts=Qwen3TTSModel.from_pretrained(str(root/'models/tts'),device_map='cpu',dtype=torch.float32,attn_implementation='sdpa')
 custom=root/'custom-reference.json'
 meta=json.loads((custom if custom.exists() else reference/'reference.json').read_text(encoding='utf-8'))
 ref=inside('enrollments',str(uuid.UUID(meta['file'].removesuffix('.wav')))) if custom.exists() else reference/'reference.wav'
 key=(str(ref),ref.stat().st_mtime_ns,meta['text'])
 if prompt is None or promptKey!=key:prompt=tts.create_voice_clone_prompt(ref_audio=str(ref),ref_text=meta['text'],x_vector_only_mode=False);promptKey=key
 # Bound each generation and keep actual Chinese sentence boundaries.
 import re
 pieces=[];current=''
 for sentence in re.findall(r'[^。！？!?\n]+[。！？!?\n]*',text):
  if len(current)+len(sentence)>160 and current:pieces.append(current);current=''
  current+=sentence
 if current:pieces.append(current)
 samples=[];sampleRate=24000
 for piece in pieces:
  stage(id,'图零零正在合成语音')
  wavs,sampleRate=tts.generate_voice_clone(text=piece,language='Chinese',voice_clone_prompt=prompt,do_sample=False,max_new_tokens=2048)
  samples.extend([np.asarray(wavs[0],dtype=np.float32),np.zeros(round(sampleRate*.08),dtype=np.float32)])
 output=inside('speech',id);audio=np.concatenate(samples);sf.write(output,audio,sampleRate,subtype='PCM_16')
 return dict(speechId=id,durationMs=round(len(audio)/sampleRate*1000))
send(dict(ready=True))
for line in sys.stdin:
 try:
  request=json.loads(line);result=work(request);send(dict(id=request['id'],ok=True,**result))
 except Exception as error:
  traceback.print_exc(file=sys.stderr);send(dict(id=request.get('id',''),ok=False,error=str(error)[:400]))
