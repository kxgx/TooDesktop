"""沿一条直线采样覆盖率，估算描边宽度/位置。
用法: python tools/profile.py <png> <axis v|h> <fixed> <from> <to> <bg_hex> <fg_hex>
"""
import sys
from pathlib import Path
import numpy as np
from PIL import Image

APP = Path(__file__).resolve().parent.parent
path = sys.argv[1]
axis = sys.argv[2]
fixed = int(sys.argv[3]); a = int(sys.argv[4]); b = int(sys.argv[5])
bg = np.array([int(sys.argv[6][i:i + 2], 16) for i in (0, 2, 4)], dtype=float)
fg = np.array([int(sys.argv[7][i:i + 2], 16) for i in (0, 2, 4)], dtype=float)
img = np.asarray(Image.open(path).convert('RGB')).astype(float)
print(path, axis, 'fixed', fixed)
tot = 0.0
for v in range(a, b + 1):
    px = img[v, fixed] if axis == 'v' else img[fixed, v]
    cov = np.clip(((px - bg) * (fg - bg)).sum() / ((fg - bg) ** 2).sum(), 0, 1)
    tot += cov
    print(f'{v:4d} rgb={tuple(int(x) for x in px)} cov={cov:.3f}')
print(f'sum_cov={tot:.3f}')
