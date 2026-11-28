"""「配置向导」首屏逐区域亚像素位移扫描（实际渲染 vs 参考图）。

算法与 `tools/shift-scan-screen.py` 相同：±2 设备像素、0.25 步长，对实际图做双线性平移，
找使平均绝对误差最小的 (dx, dy)。最优位移应全部 (0,0)；否则是迁移 bug（整块位移）。

用法：python tools/shift-scan-wizard.py [out/wizard-skia.png]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image
from scipy import ndimage

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]

ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/wizard-skia.png"
REF = ROOT / "docs/pixel-ref/wizard-dark.png"

a = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(np.float64)
b = np.asarray(Image.open(REF).convert("RGB")).astype(np.float64)

REGIONS = {
    "brand-image": (25, 12, 55, 42),
    "wordmark-text": (60, 10, 182, 45),
    "step-mark-0": (1078, 8, 1114, 45),
    "step-mark-1": (1238, 8, 1274, 45),
    "step-name-0": (1116, 8, 1190, 45),
    "step-sep-1": (1196, 24, 1234, 30),
    "h1": (520, 100, 835, 155),
    "lead": (520, 156, 1015, 196),
    "way-card-0": (520, 210, 998, 367),
    "way-card-1": (1002, 210, 1480, 367),
    "way-icon-cpu": (533, 229, 576, 271),
    "way-title-0": (534, 270, 620, 308),
    "way-hint-0": (534, 312, 905, 344),
    "way-title-1": (1018, 270, 1130, 308),
    "way-hint-1": (1018, 312, 1360, 344),
    "hw-icon": (519, 386, 542, 410),
    "hw-text": (545, 384, 1020, 415),
    "skip-text": (46, 1194, 160, 1230),
    "primary-box": (1835, 1188, 1965, 1238),
    "primary-text": (1860, 1194, 1912, 1230),
    "primary-arrow": (1914, 1200, 1938, 1225),
    "head-border": (3, 52, 1997, 57),
    "foot-border": (3, 1172, 1997, 1177),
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

    for dy in np.arange(-2, 2.0001, 0.25):
        for dx in np.arange(-2, 2.0001, 0.25):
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
print(f"{'region':22s} {'base':>6s} {'best@shift':>10s} {'dx':>6s} {'dy':>6s} {'d':>7s}")
worst = []
for name, (x0, y0, x1, y1) in REGIONS.items():
    base = int((np.abs(a[y0:y1, x0:x1] - b[y0:y1, x0:x1]).max(axis=2) > 0).sum())
    _, dx, dy = best_shift(x0, y0, x1, y1)
    n = base if (dx == 0 and dy == 0) else diff_at(x0, y0, x1, y1, dx, dy)
    print(f"{name:22s} {base:6d} {n:10d} {dx:+6.2f} {dy:+6.2f} {base - n:7d}")
    if base > 0:
        worst.append((base - n, name, base, n, dx, dy))
print("\n可被纯位移解释的差异（按收益排序）：")
for saved, name, base, n, dx, dy in sorted(worst, reverse=True)[:15]:
    print(f"  {name:22s} base={base:5d} best={n:5d} shift=({dx:+.2f},{dy:+.2f}) saved={saved}")
