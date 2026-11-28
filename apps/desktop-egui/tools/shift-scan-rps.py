"""「石头剪刀布」游戏屏逐区域亚像素位移扫描（实际渲染 vs 参考图）。

算法与 `tools/shift-scan-screen.py` 相同：±2 设备像素、0.25 步长，对实际图做双线性平移，
找使平均绝对误差最小的 (dx, dy)。最优位移应全部 (0,0)；否则是迁移 bug（整块位移）。

用法：python tools/shift-scan-rps.py [out/rps.png]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image
from scipy import ndimage

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]

ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/rps.png"
REF = ROOT / "docs/pixel-ref/rps-dark.png"

a = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(np.float64)
b = np.asarray(Image.open(REF).convert("RGB")).astype(np.float64)

REGIONS = {
    "panel-top-border": (49, 415, 316, 416),
    "panel-left-border": (25, 439, 26, 811),
    "panel-corner-tl": (25, 415, 49, 439),
    "panel-corner-br": (316, 811, 340, 835),
    "button1": (45, 546, 320, 621),
    "button1-left-border": (45, 560, 46, 608),
    "button2": (45, 628, 320, 703),
    "button3": (45, 711, 320, 785),
    "image-rock": (62, 559, 111, 608),
    "image-scissors": (62, 641, 111, 690),
    "image-paper": (62, 723, 111, 772),
    "icon-x": (292, 437, 313, 458),
    "title": (43, 433, 79, 461),
    "round": (88, 436, 129, 458),
    "score-you": (104, 471, 122, 496),
    "score-0": (133, 467, 153, 500),
    "score-colon": (165, 471, 172, 496),
    "score-tuling": (184, 467, 261, 500),
    "round-text": (43, 512, 122, 539),
    "move-rock": (124, 569, 160, 597),
    "kbd-1": (294, 572, 305, 595),
    "move-scissors": (124, 651, 160, 680),
    "move-paper": (124, 733, 143, 762),
    "foot-esc": (43, 795, 94, 819),
    "foot-keys": (249, 795, 322, 819),
}

STEP = 0.25
PAD = 3


def best_shift(x0, y0, x1, y1):
    pb = b[y0:y1, x0:x1]
    pa = a[y0 - PAD : y1 + PAD, x0 - PAD : x1 + PAD]
    base = float(np.abs(a[y0:y1, x0:x1] - pb).mean())
    best = (base, 0.0, 0.0)

    def score(dx, dy):
        p = ndimage.shift(pa, (dy, dx, 0), order=1, mode="nearest")
        sub = p[PAD : PAD + (y1 - y0), PAD : PAD + (x1 - x0)]
        return float(np.abs(sub - pb).mean())

    for dy in np.arange(-2, 2.0001, STEP):
        for dx in np.arange(-2, 2.0001, STEP):
            s = score(round(dx, 2), round(dy, 2))
            if s < best[0]:
                best = (s, round(float(dx), 2), round(float(dy), 2))
    return best


def diff_at(x0, y0, x1, y1, dx, dy):
    pb = b[y0:y1, x0:x1]
    pa = a[y0 - PAD : y1 + PAD, x0 - PAD : x1 + PAD]
    p = ndimage.shift(pa, (dy, dx, 0), order=1, mode="nearest")
    sub = p[PAD : PAD + (y1 - y0), PAD : PAD + (x1 - x0)]
    return int((np.abs(sub - pb).max(axis=2) > 0).sum())


print(f"actual={ACTUAL}")
print(f"ref={REF}")
print(f"{'region':22s} {'base':>6s} {'best@shift':>10s} {'dx':>6s} {'dy':>6s} {'saved':>7s}")
worst = []
for name, (x0, y0, x1, y1) in REGIONS.items():
    base = int((np.abs(a[y0:y1, x0:x1] - b[y0:y1, x0:x1]).max(axis=2) > 0).sum())
    _, dx, dy = best_shift(x0, y0, x1, y1)
    n = base if (dx == 0 and dy == 0) else diff_at(x0, y0, x1, y1, dx, dy)
    print(f"{name:22s} {base:6d} {n:10d} {dx:+6.2f} {dy:+6.2f} {base - n:7d}")
    if base > 0:
        worst.append((base - n, name, base, n, dx, dy))

print("\n可被纯位移解释的差异（按收益排序）：")
non_zero = 0
for saved, name, base, n, dx, dy in sorted(worst, reverse=True)[:15]:
    print(
        f"  {name:22s} base={base:5d} best={n:5d} shift=({dx:+.2f},{dy:+.2f}) saved={saved}"
    )
    if dx != 0 or dy != 0:
        non_zero += 1
print(f"\n最优位移非 (0,0) 的区域：{non_zero}（>0 即存在整块位移，需查迁移 bug）")
