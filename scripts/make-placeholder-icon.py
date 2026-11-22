# Draws the placeholder application icon in resources/branding (Pillow required): python scripts/make-placeholder-icon.py
from PIL import Image, ImageDraw
S=1024
def make():
    im=Image.new('RGBA',(S,S),(0,0,0,0)); d=ImageDraw.Draw(im)
    pink=(240,138,176,255); deep=(214,92,140,255); blue=(108,170,232,255); white=(255,255,255,255)
    d.rounded_rectangle([40,40,S-40,S-40],radius=220,fill=pink)
    # monitor
    d.rounded_rectangle([200,250,824,690],radius=70,fill=white)
    d.rounded_rectangle([250,300,774,640],radius=40,fill=(255,236,244,255))
    d.rectangle([462,690,562,790],fill=white)
    d.rounded_rectangle([340,770,684,830],radius=30,fill=white)
    # orb (a small companion on the screen)
    d.ellipse([402,360,622,580],fill=blue)
    d.ellipse([462,430,492,470],fill=white); d.ellipse([532,430,562,470],fill=white)
    d.arc([472,470,552,530],start=20,end=160,fill=white,width=14)
    return im
big=make()
import os
out=os.path.join(os.path.dirname(os.path.abspath(__file__)),'..','resources','branding')+os.sep
for n in [16,24,32,48,64,128,256,512]:
    big.resize((n,n),Image.LANCZOS).save(out+f'icon-{n}.png',optimize=True)
big.resize((256,256),Image.LANCZOS).save(out+'TooDesktop.ico',sizes=[(16,16),(24,24),(32,32),(48,48),(64,64),(128,128),(256,256)])
print('ok')
