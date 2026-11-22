"""Measure character alpha bounds; never resample or rewrite the supplied portraits."""
from pathlib import Path
from PIL import Image
import hashlib,json
root=Path(__file__).resolve().parents[1]
result={}
for path in sorted((root/'resources/characters/outfits').glob('collection-*/*-cover.png')):
    with Image.open(path) as image:
        w,h=image.size
        box=image.getchannel('A').point(lambda a:255 if a>32 else 0).getbbox()
        if box is None:raise ValueError('Empty character: '+path.name)
        x,y,right,bottom=box
        result[path.name]=dict(width=w,height=h,x=x/w,y=y/h,bodyWidth=(right-x)/w,bodyHeight=(bottom-y)/h,sha256=hashlib.sha256(path.read_bytes()).hexdigest())
(root/'resources/characters/cover-layout.json').write_text(json.dumps(result,indent=2)+'\n',encoding='utf-8')
print(f'Measured {len(result)} original covers without modifying image bytes.')
