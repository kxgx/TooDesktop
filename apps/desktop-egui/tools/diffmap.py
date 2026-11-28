"""差异 ASCII 图：python tools/diffmap.py <refkey> <x0> <y0> <x1> <y1>"""
import sys
from pathlib import Path
import numpy as np
from PIL import Image

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
x0, y0, x1, y1 = [int(v) for v in sys.argv[1:5]]
ref = {'chat': ROOT / 'docs/pixel-ref/chat-dark.png', 'settings': ROOT / 'docs/pixel-ref/settings-models-dark.png'}[sys.argv[5]] if len(sys.argv) > 5 else None
card = np.asarray(Image.open(APP / 'out/skia-card.png').convert('RGB')).astype(int)
r = np.asarray(Image.open(ref).convert('RGB')).astype(int)
print(f'region ({x0},{y0})-({x1},{y1})  ' + ''.join(str((x0 + i) // 100 % 10) for i in range(x1 - x0)))
print(' ' * 10 + ''.join(str((x0 + i) // 10 % 10) for i in range(x1 - x0)))
print(' ' * 10 + ''.join(str((x0 + i) % 10) for i in range(x1 - x0)))
for y in range(y0, y1):
    row = ''
    for x in range(x0, x1):
        d = int(np.abs(card[y, x] - r[y, x]).max())
        row += '.' if d == 0 else ('+' if d <= 32 else ('*' if d <= 96 else '#'))
    print(f'{y:5d}     {row}')
