import json, sys
from pathlib import Path
from fontTools.ttLib import TTFont

APP = Path(__file__).resolve().parent.parent
d = json.load(open(sys.argv[1] if len(sys.argv) > 1 else APP / 'out/dom-settings.json', encoding='utf-8'))
key = sys.argv[2] if len(sys.argv) > 2 else 'line0'
t = d['texts'][key]
font = TTFont(APP / 'assets/fonts/TooDesktopSans-400.woff2')
upem = font['head'].unitsPerEm
cmap = font.getBestCmap()
hmtx = font['hmtx']
size = float(t['font']['size'].rstrip('px'))
print('element', t['element'], 'size', size, 'rect', t['rect'])
print('idx ch    x        w        dx_prev   hmtx@size  diff')
prev = None
cum = t['rect']['x']
for i, c in enumerate(t['chars']):
    ch = c['ch']
    x = c['rect']['x']
    w = c['rect']['w']
    dx = None if prev is None else x - prev
    g = cmap.get(ord(ch))
    adv = None if g is None else hmtx[g][0] / upem * size
    print(f'{i:3d} {ch!r:6s} {x:9.3f} {w:8.3f}  {("" if dx is None else f"{dx:8.3f}")}  {("" if adv is None else f"{adv:9.3f}")}')
    prev = x
