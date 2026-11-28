"""「音乐模式」屏逐区域亚像素位移扫描（结构位移检查）。

对每个关注区域，在 ±2 设备像素内以 0.25 步长搜索最佳 (dx, dy)（对实际渲染图的区域
做双线性平移），输出 base（不位移的差异像素）/ best（最佳位移后的差异像素）/ 位移。
最优位移应全部为 (0,0)：任何整块位移都是迁移 bug（不是 AA）。

用法（apps/desktop-egui 下）：
    python tools/shift-scan-music.py out/music-mode.png [out/music-mode-shift.txt]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image
from scipy import ndimage

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/music-mode.png"
REF = ROOT / "docs/pixel-ref/music-mode-dark.png"
OUT = Path(sys.argv[2]) if len(sys.argv) > 2 else APP / "out/music-mode-shift.txt"

a = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(np.float64)
b = np.asarray(Image.open(REF).convert("RGB")).astype(np.float64)

# 区域（设备像素；x0, y0, x1, y1）
REGIONS = {
    # 弹窗结构
    "dialog-border-top": (675, 424, 1325, 427),
    "dialog-border-left": (674, 425, 677, 825),
    "dialog-geometry": (675, 425, 1325, 825),
    "header-border": (676, 512, 1325, 515),
    "preference-border": (676, 731, 1325, 734),
    "primary-button": (700, 620, 855, 670),
    "checkbox": (1274, 764, 1302, 792),
    # 文字
    "text-eyebrow": (704, 442, 800, 466),
    "text-dialog-h2": (704, 466, 800, 496),
    "text-controls-title": (748, 532, 850, 570),
    "text-controls-subtitle": (748, 574, 952, 602),
    "text-enter": (742, 632, 850, 657),
    "text-manage": (905, 632, 990, 657),
    "text-note": (700, 680, 1022, 706),
    "text-preference-label": (700, 748, 840, 780),
    "text-preference-small": (700, 780, 1038, 806),
    # 图标
    "icon-disc3": (700, 552, 738, 590),
    "icon-close-x": (1258, 454, 1286, 481),
    "icon-play": (714, 632, 740, 658),
    "icon-settings2": (878, 632, 906, 660),
    # 底图（压暗后的角色主页，抽查结构块）
    "bg-appbar": (0, 0, 2000, 54),
    "bg-sidebar": (0, 130, 279, 1120),
    "bg-stage-above-dialog": (675, 130, 1325, 425),
    "bg-stage-left": (280, 130, 675, 1120),
    "bg-stage-right": (1325, 130, 1550, 1120),
    "bg-stage-below-dialog": (675, 825, 1325, 1120),
    "bg-rail": (1550, 130, 2000, 1120),
    "bg-player": (280, 1170, 2000, 1250),
}

STEP = 0.25
PAD = 3


def _padded(x0, y0, x1, y1):
    """带 PAD 的区域切片 + 去掉越界部分后的偏移。"""
    ax0, ay0 = max(0, x0 - PAD), max(0, y0 - PAD)
    ax1, ay1 = min(a.shape[1], x1 + PAD), min(a.shape[0], y1 + PAD)
    ox, oy = x0 - ax0, y0 - ay0
    return ax0, ay0, ax1, ay1, ox, oy


def best_shift(x0, y0, x1, y1):
    pb = b[y0:y1, x0:x1]
    ax0, ay0, ax1, ay1, ox, oy = _padded(x0, y0, x1, y1)
    pa = a[ay0:ay1, ax0:ax1]
    base = float(np.abs(a[y0:y1, x0:x1] - pb).mean())
    best = (base, 0.0, 0.0)

    def score(dx, dy):
        p = ndimage.shift(pa, (dy, dx, 0), order=1, mode="nearest")
        sub = p[oy : oy + (y1 - y0), ox : ox + (x1 - x0)]
        return float(np.abs(sub - pb).mean())

    for dy in np.arange(-2, 2.01, 1.0):
        for dx in np.arange(-2, 2.01, 1.0):
            s = score(dx, dy)
            if s < best[0]:
                best = (s, float(dx), float(dy))
    for dy in np.arange(-2, 2.0001, STEP):
        for dx in np.arange(-2, 2.0001, STEP):
            s = score(round(dx, 2), round(dy, 2))
            if s < best[0]:
                best = (s, round(float(dx), 2), round(float(dy), 2))
    return best


def diff_at(x0, y0, x1, y1, dx, dy):
    pb = b[y0:y1, x0:x1]
    ax0, ay0, ax1, ay1, ox, oy = _padded(x0, y0, x1, y1)
    pa = a[ay0:ay1, ax0:ax1]
    p = ndimage.shift(pa, (dy, dx, 0), order=1, mode="nearest")
    sub = p[oy : oy + (y1 - y0), ox : ox + (x1 - x0)]
    return int((np.abs(sub - pb).max(axis=2) > 0).sum())


lines = []
lines.append(f"actual={ACTUAL}")
lines.append(f"ref={REF}")
lines.append(f"{'region':24s} {'base':>6s} {'best@shift':>10s} {'dx':>6s} {'dy':>6s} {'saved':>7s}")
nonzero = []
for name, (x0, y0, x1, y1) in REGIONS.items():
    base = int((np.abs(a[y0:y1, x0:x1] - b[y0:y1, x0:x1]).max(axis=2) > 0).sum())
    _, dx, dy = best_shift(x0, y0, x1, y1)
    n = base if (dx == 0 and dy == 0) else diff_at(x0, y0, x1, y1, dx, dy)
    lines.append(f"{name:24s} {base:6d} {n:10d} {dx:+6.2f} {dy:+6.2f} {base - n:7d}")
    if base > 0:
        nonzero.append((base - n, name, base, dx, dy))
lines.append("")
lines.append("可被纯位移解释的差异（按收益排序）：")
for saved, name, base, dx, dy in sorted(nonzero, reverse=True)[:15]:
    lines.append(f"  {name:24s} base={base:5d} shift=({dx:+.2f},{dy:+.2f}) saved={saved}")
moved = [(s, n, dx, dy) for s, n, b0, dx, dy in nonzero if (dx != 0 or dy != 0)]
lines.append("")
lines.append(f"最优位移非 (0,0) 的区域：{len(moved)}（{moved[:6]}）")
text = "\n".join(lines)
print(text)
OUT.write_text(text + "\n", encoding="utf-8")
print(f"\n写出 {OUT}")
