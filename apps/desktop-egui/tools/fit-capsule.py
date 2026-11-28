"""从参考图拟合圆角胶囊几何：逐行计算覆盖率总和（=该行形状宽度），
反推外接框宽度、圆角半径、垂直中心。
用法: python tools/fit-capsule.py <png> <x0> <x1> <y0> <y1> <bg_hex> <fg_hex>
"""
import sys
from pathlib import Path
import numpy as np
from PIL import Image

path = sys.argv[1]
x0, x1, y0, y1 = [int(v) for v in sys.argv[2:6]]
bg = np.array([int(sys.argv[6][i:i + 2], 16) for i in (0, 2, 4)], dtype=float)
fg = np.array([int(sys.argv[7][i:i + 2], 16) for i in (0, 2, 4)], dtype=float)
img = np.asarray(Image.open(path).convert('RGB')).astype(float)[y0:y1, x0:x1]
cov = np.clip(((img - bg) * (fg - bg)).sum(axis=2) / ((fg - bg) ** 2).sum(), 0, 1)
rows = cov.sum(axis=1)
print('y  ink  left  right')
for i, v in enumerate(rows):
    if v <= 0.01:
        continue
    row = cov[i]
    nz = np.where(row > 0.0)[0]
    print(f'{y0 + i:5d} {v:7.3f} {x0 + nz.min():7.1f} {x0 + nz.max():7.1f}')
# 简单拟合：用最大宽度行与面积估矩形
maxw = rows.max()
ys = np.where(rows > 0.01)[0]
print('height rows', len(ys), 'max width', round(maxw, 3), 'max-row y', y0 + int(rows.argmax()))
print('area', round(rows.sum(), 3), 'bbox h', len(ys))
