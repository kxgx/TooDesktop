"""「石头剪刀布」游戏屏逐文字/图元墨迹质心偏移（实际渲染 - 参考图，设备像素）。

与 `tools/text-centroid.py` 同一算法；区域表按 rps 控件窗 DOM（`out/rps-dom.json`）推导。
用法：python tools/text-centroid-rps.py [out/rps.png]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/rps.png"
REF = ROOT / "docs/pixel-ref/rps-dark.png"

A = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(np.float64)
B = np.asarray(Image.open(REF).convert("RGB")).astype(np.float64)

GLASS = (109, 100, 107)
INK = (249, 238, 231)
ACCENT = (243, 178, 199)

# name: (x0, y0, x1, y1, bg, fg) —— 设备像素，只框墨迹（避开边框/位图）。
REGIONS = {
    "title 猜拳": (43, 433, 79, 461, GLASS, INK),
    "round 第 1 局": (88, 436, 129, 458, GLASS, INK),
    "you 你": (104, 471, 122, 496, GLASS, INK),
    "score-0": (133, 467, 153, 500, GLASS, ACCENT),
    "colon :": (165, 471, 172, 496, GLASS, INK),
    "score-1": (184, 467, 204, 500, GLASS, ACCENT),
    "tuling 图零零": (216, 471, 261, 496, GLASS, INK),
    "choosing 选一个手势": (43, 512, 122, 539, GLASS, INK),
    "move 石头": (124, 569, 160, 597, GLASS, INK),
    "kbd 1": (294, 572, 305, 595, GLASS, INK),
    "move 剪刀": (124, 651, 160, 680, GLASS, INK),
    "kbd 2": (294, 654, 305, 677, GLASS, INK),
    "move 布": (124, 733, 143, 762, GLASS, INK),
    "kbd 3": (294, 736, 305, 760, GLASS, INK),
    "foot Esc 退出": (43, 795, 94, 819, GLASS, INK),
    "foot 1 / 2 / 3 出拳": (249, 795, 322, 819, GLASS, INK),
    "icon X": (292, 437, 313, 458, GLASS, INK),
    "image 石头": (62, 559, 111, 608, GLASS, INK),
    "image 剪刀": (62, 641, 111, 690, GLASS, INK),
    "image 布": (62, 723, 111, 772, GLASS, INK),
}


def centroid(img, x0, y0, x1, y1, bg, fg):
    sub = img[y0:y1, x0:x1]
    bg = np.array(bg, float)
    fg = np.array(fg, float)
    alpha = np.clip(((sub - bg) / (fg - bg)).mean(axis=2), 0.0, 1.0)
    total = alpha.sum()
    if total <= 0:
        return None, 0.0
    ys, xs = np.mgrid[y0:y1, x0:x1]
    return ((alpha * xs).sum() / total, (alpha * ys).sum() / total), total


print(f"actual={ACTUAL}")
print(f"{'region':22s} {'dx':>7s} {'dy':>7s} {'mass_ratio':>10s}")
rows = []
for name, (x0, y0, x1, y1, bg, fg) in REGIONS.items():
    ca, ma = centroid(A, x0, y0, x1, y1, bg, fg)
    cb, mb = centroid(B, x0, y0, x1, y1, bg, fg)
    if ca is None or cb is None:
        print(f"{name:22s} {'-':>7s} {'-':>7s} {'-':>10s}")
        continue
    dx = ca[0] - cb[0]
    dy = ca[1] - cb[1]
    ratio = ma / mb if mb else 0.0
    rows.append((abs(dx) + abs(dy), name, dx, dy, ratio))
    print(f"{name:22s} {dx:+7.3f} {dy:+7.3f} {ratio:10.4f}")

print("\n按 |dx|+|dy| 排序（文字 >0.15 / 图标图像 >0.3 设备像素为位移误差）：")
bad = 0
for score, name, dx, dy, ratio in sorted(rows, reverse=True):
    limit = 0.3 if name.startswith(("icon", "image")) else 0.15
    if score > limit:
        bad += 1
        print(f"  {name:22s} dx={dx:+.3f} dy={dy:+.3f}（超限 {limit}）")
print(f"超限区域：{bad} / {len(rows)}")
