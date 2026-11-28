"""「配置向导」首屏逐文字区域墨迹质心偏移（实际渲染 - 参考图，设备像素）。

与 `tools/text-centroid.py` 同一算法；区域表按向导首屏 DOM（wizard-dom.json）推导。
用法：python tools/text-centroid-wizard.py [out/wizard-skia.png]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/wizard-skia.png"
REF = ROOT / "docs/pixel-ref/wizard-dark.png"

A = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(np.float64)
B = np.asarray(Image.open(REF).convert("RGB")).astype(np.float64)

CANVAS = (0x1B, 0x1B, 0x1E)
PANEL = (0x24, 0x24, 0x27)
WASH = (0x35, 0x25, 0x2E)
TEXT = (0xED, 0xED, 0xF0)
MUTED = (0xA1, 0xA1, 0xAD)
ACCENT_TEXT = (0xF5, 0xA3, 0xBC)
PRIMARY_TEXT = (0x2A, 0x15, 0x20)
PINKBG = (0xF0, 0x8A, 0xA8)

# name: (x0, y0, x1, y1, bg, fg) —— 设备像素，只框文字墨迹（避开边框/图标）。
REGIONS = {
    "wordmark": (60, 10, 182, 45, PANEL, TEXT),
    "step-name-0": (1116, 8, 1190, 45, PANEL, TEXT),
    "step-name-1": (1276, 8, 1365, 45, PANEL, MUTED),
    "step-name-2": (1452, 8, 1525, 45, PANEL, MUTED),
    "step-name-3": (1612, 8, 1685, 45, PANEL, MUTED),
    "step-name-4": (1772, 8, 1812, 45, PANEL, MUTED),
    "step-num-0": (1085, 15, 1108, 39, WASH, ACCENT_TEXT),
    "step-num-1": (1245, 15, 1268, 39, PANEL, MUTED),
    "step-num-2": (1421, 15, 1444, 39, PANEL, MUTED),
    "step-num-3": (1581, 15, 1604, 39, PANEL, MUTED),
    "step-num-4": (1741, 15, 1764, 39, PANEL, MUTED),
    "h1": (520, 100, 835, 155, CANVAS, TEXT),
    "lead": (520, 156, 1015, 196, CANVAS, MUTED),
    "way-title-0": (534, 270, 620, 308, WASH, ACCENT_TEXT),
    "way-hint-0": (534, 312, 905, 344, WASH, MUTED),
    "way-title-1": (1018, 270, 1130, 308, CANVAS, TEXT),
    "way-hint-1": (1018, 312, 1360, 344, CANVAS, MUTED),
    "hw": (545, 384, 1020, 415, CANVAS, MUTED),
    "skip": (46, 1194, 160, 1230, PANEL, MUTED),
    "next": (1860, 1194, 1912, 1230, PINKBG, PRIMARY_TEXT),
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
