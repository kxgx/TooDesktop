"""逐区域亚像素位移扫描（「设置 → 运行方式」vs 参考图）。

对每个关注区域，在 ±2 设备像素内以 0.25 步长搜索最佳 (dx, dy)（对实际渲染图的区域
做双线性平移），输出 base（不位移的差异像素）/ best（最佳位移后的差异像素）/ 位移。
判据 = 平均绝对误差（对亚像素位移更敏感）；**最优位移应全部 (0,0)**，出现非零即结构位移。

依赖 scipy（系统 Python：`python tools/shift-scan-runtime.py`）。

用法：python tools/shift-scan-runtime.py [out/settings-runtime.png]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image
from scipy import ndimage

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/settings-runtime.png"
REF = ROOT / "docs/pixel-ref/settings-runtime-dark.png"

a = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(np.float64)
b = np.asarray(Image.open(REF).convert("RGB")).astype(np.float64)

REGIONS = {
    # 顶栏
    "brand-image": (34, 10, 68, 44),
    "wordmark-text": (70, 14, 162, 44),
    "breadcrumb": (200, 12, 242, 40),
    "icon-help": (1703, 14, 1728, 38),
    "icon-moon": (1744, 15, 1768, 38),
    "icon-settings": (1784, 15, 1808, 38),
    "dot-status": (1803, 12, 1811, 21),
    # 侧栏
    "nav-icon-0": (22, 84, 46, 108),
    "nav-label-0": (54, 86, 130, 108),
    "nav-icon-4": (22, 292, 46, 316),
    "nav-label-4": (54, 294, 170, 318),
    "bottom-icon": (22, 1128, 46, 1152),
    "bottom-label": (54, 1130, 120, 1152),
    "bottom2-icon": (22, 1172, 46, 1196),
    "bottom2-label": (54, 1172, 90, 1196),
    "bottom-warn-dot": (243, 1176, 258, 1193),
    "sidebar-active": (12, 1160, 266, 1210),
    # 设置导航
    "h1": (300, 100, 360, 130),
    "nav-active-block": (296, 154, 588, 240),
    "set-icon-0": (311, 180, 339, 205),
    "set-label-0": (345, 168, 430, 194),
    "set-hint-0": (345, 196, 440, 222),
    "set-icon-3": (311, 425, 339, 450),
    "set-label-3": (345, 415, 430, 440),
    "set-hint-5": (345, 598, 500, 620),
    "set-warn-dot": (556, 595, 573, 612),
    # 页头
    "h2": (650, 95, 770, 132),
    "header-p": (650, 143, 1600, 172),
    # 卡片 / 标题行
    "card-title": (680, 218, 765, 255),
    "reset-icon": (1418, 224, 1448, 252),
    "reset-text": (1440, 222, 1572, 252),
    # 方式选择
    "way0-icon": (690, 288, 735, 328),
    "way0-label": (693, 331, 740, 365),
    "way0-hint": (693, 373, 1016, 400),
    "way1-icon": (1145, 288, 1185, 328),
    "way1-label": (1147, 331, 1250, 365),
    "way1-hint": (1147, 373, 1436, 400),
    "way0-card": (683, 273, 1123, 421),
    "way1-card": (1137, 273, 1577, 421),
    # 模型摘要
    "summary-card": (683, 440, 1577, 531),
    "summary-icon": (700, 470, 732, 500),
    "summary-strong": (740, 455, 915, 487),
    "summary-small": (740, 486, 1260, 513),
    "summary-button": (1428, 465, 1556, 505),
    "summary-arrow": (1520, 472, 1546, 498),
    # 高级折叠行
    "advanced-triangle": (682, 556, 696, 578),
    "advanced-text": (699, 549, 1062, 583),
    # 权限区
    "perm-h3": (680, 610, 810, 643),
    "perm-note": (680, 653, 1284, 685),
    "persona0": (683, 700, 973, 790),
    "persona1": (985, 700, 1275, 790),
    "persona2": (1287, 700, 1577, 790),
    "local-only": (680, 787, 1060, 816),
    "card-body": (660, 200, 1600, 850),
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

    coarse = []
    for dy in np.arange(-2, 2.01, 1.0):
        for dx in np.arange(-2, 2.01, 1.0):
            coarse.append((score(dx, dy), dx, dy))
    coarse.sort()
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
nonzero = []
for name, (x0, y0, x1, y1) in REGIONS.items():
    base = int((np.abs(a[y0:y1, x0:x1] - b[y0:y1, x0:x1]).max(axis=2) > 0).sum())
    _, dx, dy = best_shift(x0, y0, x1, y1)
    n = base if (dx == 0 and dy == 0) else diff_at(x0, y0, x1, y1, dx, dy)
    print(f"{name:22s} {base:6d} {n:10d} {dx:+6.2f} {dy:+6.2f} {base - n:7d}")
    if base > 0:
        worst.append((base - n, name, base, n, dx, dy))
    if dx != 0 or dy != 0:
        nonzero.append((name, dx, dy, base, n))
print("\n可被纯位移解释的差异（按收益排序）：")
for saved, name, base, n, dx, dy in sorted(worst, reverse=True)[:15]:
    print(f"  {name:22s} base={base:5d} best={n:5d} shift=({dx:+.2f},{dy:+.2f}) saved={saved}")
print(f"\n最优位移非 (0,0) 的区域：{len(nonzero)}")
for name, dx, dy, base, n in nonzero:
    print(f"  {name:22s} shift=({dx:+.2f},{dy:+.2f}) base={base} best={n}")
