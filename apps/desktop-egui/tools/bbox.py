"""图标/图形边界测量：在给定区域找「显著异于背景色」的像素 bbox 与逐行 x 范围。
用法: python tools/bbox.py <png> <x0> <y0> <x1> <y1> [bg_hex]
"""
import sys
from pathlib import Path
import numpy as np
from PIL import Image

APP = Path(__file__).resolve().parent.parent
path = sys.argv[1]
x0, y0, x1, y1 = [int(v) for v in sys.argv[2:6]]
bg = np.array([int(sys.argv[6][i:i + 2], 16) for i in (0, 2, 4)]) if len(sys.argv) > 6 else None
img = np.asarray(Image.open(path).convert('RGB')).astype(int)[y0:y1, x0:x1]
if bg is None:
    bg = np.median(img.reshape(-1, 3), axis=0).astype(int)
d = np.abs(img - bg).max(axis=2)
mask = d > 12
ys, xs = np.where(mask)
print(f'{path}: {len(xs)} px bbox=({xs.min()},{ys.min()})-({xs.max()},{ys.max()})')
for yy in range(ys.min(), ys.max() + 1):
    row = np.where(mask[yy])[0]
    if len(row):
        print(f'  y={yy:3d} x={row.min():3d}..{row.max():3d} n={len(row):2d} maxd={d[yy][row].max()}')
