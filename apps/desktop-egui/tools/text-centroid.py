"""逐文字区域墨迹质心偏移（实际渲染 - 参考图）。

对每个文字区域用「覆盖率 = (像素 - 底色) / (字色 - 底色)」的 alpha 加权质心，
估计实际渲染相对参考图的亚像素偏移 (dx, dy)（设备像素）。
质心对 LCD 亚像素相位不敏感，适合反推 Chromium 的真实文本原点（分数像素）。

用法：python tools/text-centroid.py [out/settings-models-skia.png]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/settings-models-skia.png"
REF = ROOT / "docs/pixel-ref/settings-models-dark.png"

A = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(np.float64)
B = np.asarray(Image.open(REF).convert("RGB")).astype(np.float64)

CANVAS = (0x1B, 0x1B, 0x1E)
SHELL = (0x14, 0x14, 0x16)
PANEL = (0x24, 0x24, 0x27)
WASH = (0x35, 0x25, 0x2E)
TEXT = (0xED, 0xED, 0xF0)
TEXT2 = (0xC4, 0xC4, 0xCE)
MUTED = (0xA1, 0xA1, 0xAD)
PRIMARY_TEXT = (0x2A, 0x15, 0x20)
PINKBG = (0xF0, 0x8A, 0xA8)

# name: (x0, y0, x1, y1, bg, fg)
REGIONS = {
    "wordmark": (70, 14, 162, 42, SHELL, TEXT),
    "breadcrumb": (200, 12, 242, 40, SHELL, TEXT),
    "nav-label-0": (54, 86, 120, 106, SHELL, TEXT2),
    "nav-label-1": (54, 138, 120, 158, SHELL, TEXT2),
    "nav-label-4": (54, 294, 170, 316, SHELL, TEXT2),
    "bottom-label": (54, 1132, 120, 1152, SHELL, TEXT2),
    "bottom2-label": (54, 1172, 90, 1196, WASH, (0xF5, 0xA3, 0xBC)),
    "h1": (300, 100, 360, 130, CANVAS, TEXT),
    "set-label-0": (345, 168, 430, 192, CANVAS, TEXT),
    "set-hint-0": (345, 196, 440, 218, CANVAS, MUTED),
    "h2": (650, 95, 700, 132, CANVAS, TEXT),
    "header-p1-a": (655, 148, 900, 172, CANVAS, MUTED),
    "header-p1-b": (1380, 148, 1560, 172, CANVAS, MUTED),
    "header-p2-a": (655, 174, 900, 198, CANVAS, MUTED),
    "header-p2-b": (1380, 174, 1560, 198, CANVAS, MUTED),
    "ready": (680, 244, 790, 272, PANEL, TEXT),
    "hw-a": (704, 280, 900, 306, PANEL, MUTED),
    "hw-b": (1420, 280, 1560, 306, PANEL, MUTED),
    "btn1-text": (1330, 262, 1440, 288, PANEL, TEXT),
    "btn2-text": (1502, 262, 1600, 288, PANEL, TEXT),
    "dl-title": (740, 352, 1000, 378, WASH, TEXT),
    "dl-line0-a": (740, 386, 1000, 410, WASH, TEXT2),
    "dl-line0-b": (1540, 386, 1600, 410, WASH, TEXT2),
    "dl-line1": (740, 410, 1140, 434, WASH, TEXT2),
    "btn-primary-text": (1480, 384, 1545, 412, PINKBG, PRIMARY_TEXT),
    "manual-a": (697, 484, 900, 506, PANEL, TEXT2),
    "manual-b": (1020, 484, 1060, 506, PANEL, TEXT2),
    "dir": (680, 536, 920, 562, PANEL, MUTED),
    "more-a": (700, 634, 800, 662, PANEL, TEXT),
    "more-b": (940, 634, 980, 662, PANEL, TEXT),
}


def centroid(img, x0, y0, x1, y1, bg, fg):
    sub = img[y0:y1, x0:x1]
    bg = np.array(bg, float)
    fg = np.array(fg, float)
    a = ((sub - bg) / (fg - bg)).mean(axis=2)
    a = np.clip(a, 0.0, 1.0)
    total = a.sum()
    if total <= 0:
        return None, 0.0
    ys, xs = np.mgrid[y0:y1, x0:x1]
    return ((a * xs).sum() / total, (a * ys).sum() / total), total


print(f"actual={ACTUAL}")
print(f"{'region':16s} {'dx':>7s} {'dy':>7s} {'mass_ratio':>10s}")
rows = []
for name, (x0, y0, x1, y1, bg, fg) in REGIONS.items():
    ca, ma = centroid(A, x0, y0, x1, y1, bg, fg)
    cb, mb = centroid(B, x0, y0, x1, y1, bg, fg)
    if ca is None or cb is None:
        print(f"{name:16s} {'-':>7s} {'-':>7s} {'-':>10s}")
        continue
    dx = ca[0] - cb[0]
    dy = ca[1] - cb[1]
    ratio = ma / mb if mb else 0.0
    rows.append((abs(dx) + abs(dy), name, dx, dy, ratio))
    print(f"{name:16s} {dx:+7.3f} {dy:+7.3f} {ratio:10.4f}")

print("\n按 |dx|+|dy| 排序（>0.15 设备像素即为原点误差）：")
for score, name, dx, dy, ratio in sorted(rows, reverse=True):
    if score > 0.15:
        print(f"  {name:16s} dx={dx:+.3f} dy={dy:+.3f}")
