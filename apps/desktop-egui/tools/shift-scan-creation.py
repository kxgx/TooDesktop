"""「AI 创作画布」逐区域亚像素位移扫描（迁移后 vs 参考图）。

对每个文字/节点/工具条/按钮区域，在 ±2 设备像素内以 0.25 步长做双线性平移，输出
base（不位移差异）/ best（最佳位移差异）/ (dx, dy)。最优位移应为 (0,0)；若整块元素
出现 ±1 设备像素的最优位移，那是迁移 bug 而不是 AA。

用法：python tools/shift-scan-creation.py [out/creation-canvas.png]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image
from scipy import ndimage

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/creation-canvas.png"
REF = ROOT / "docs/pixel-ref/creation-canvas-dark.png"

A = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(float)
B = np.asarray(Image.open(REF).convert("RGB")).astype(float)

# 设备像素区域 (x0, y0, x1, y1)
REGIONS = {
    "wordmark": (70, 14, 165, 42),
    "project": (200, 10, 350, 45),
    "save": (480, 10, 550, 45),
    "nav3-ring": (0, 220, 275, 285),
    "projects-heading": (15, 355, 80, 400),
    "sidebar-bottom": (15, 1115, 270, 1205),
    "prompt-header": (350, 195, 450, 215),
    "prompt-empty": (370, 240, 530, 280),
    "gen-header": (712, 150, 800, 175),
    "gen-empty": (840, 235, 895, 275),
    "gen-refs": (960, 355, 1020, 385),
    "out-header": (1125, 182, 1215, 205),
    "out-empty": (1240, 255, 1285, 290),
    "variant": (820, 105, 880, 128),
    "composer-title": (585, 415, 655, 450),
    "capability": (670, 415, 790, 450),
    "advanced": (1110, 415, 1148, 450),
    "ref-label": (593, 515, 655, 545),
    "add1-label": (700, 502, 740, 525),
    "placeholder": (585, 562, 950, 612),
    "hint": (585, 675, 830, 710),
    "model": (610, 728, 705, 755),
    "aspect": (855, 728, 900, 755),
    "resolution": (955, 728, 1005, 755),
    "submit": (1070, 728, 1145, 755),
    "duration": (585, 775, 700, 800),
    "max15s": (1120, 775, 1150, 800),
    "zoom": (1845, 1160, 1890, 1195),
    "canvas-toolbar": (305, 1155, 610, 1201),
    "view-tools": (1803, 1156, 1982, 1202),
    "thumb-track": (685, 780, 1120, 805),
    "grid-clean": (1450, 900, 1790, 1140),
}

print(f"actual={ACTUAL}")
for name, (x0, y0, x1, y1) in REGIONS.items():
    a = A[y0:y1, x0:x1]
    b = B[y0:y1, x0:x1]
    base = int((np.abs(a - b).max(axis=2) > 0).sum())
    best = (10**18, 0.0, 0.0)
    for dy in np.arange(-2.0, 2.0001, 0.25):
        for dx in np.arange(-2.0, 2.0001, 0.25):
            sh = ndimage.shift(a, shift=(dy, dx, 0), order=1, mode="nearest")
            n = int((np.abs(sh - b).max(axis=2) > 0).sum())
            if n < best[0]:
                best = (n, dx, dy)
    print(f"{name:20s} base={base:5d} best={best[0]:5d} dx={best[1]:+.2f} dy={best[2]:+.2f}")
