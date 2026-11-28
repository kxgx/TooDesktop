"""逐区域亚像素位移扫描（迁移后的整屏 vs 参考图）。

对每个关注区域，在 ±2 设备像素内以 0.25 步长搜索最佳 (dx, dy)（对实际渲染图的区域
做双线性平移），输出：base（不位移的差异像素）/ best（最佳位移后的差异像素）/ 位移。

用途：定位「文字 x/y 原点」类的系统误差（如 Chromium 的分数像素起点），
与文字的 1/64 设备像素网格配合使用。用法：

    python tools/shift-scan-screen.py [out/settings-models-skia.png]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image
from scipy import ndimage

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]

ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/settings-models-skia.png"
REF = ROOT / "docs/pixel-ref/settings-models-dark.png"

a = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(np.float64)
b = np.asarray(Image.open(REF).convert("RGB")).astype(np.float64)

# 区域（设备像素；x0, y0, x1, y1）——按屏幕元素分组。
REGIONS = {
    # 顶栏
    "wordmark-image": (34, 10, 68, 44),
    "wordmark-text": (70, 14, 162, 44),
    "breadcrumb": (200, 12, 242, 40),
    "icon-help": (1703, 14, 1728, 38),
    "icon-moon": (1744, 15, 1768, 38),
    "icon-settings": (1784, 15, 1808, 38),
    # 侧栏
    "nav-icon-0": (22, 84, 46, 108),
    "nav-label-0": (54, 86, 120, 106),
    "nav-icon-1": (22, 136, 46, 160),
    "nav-label-1": (54, 138, 120, 158),
    "nav-icon-2": (22, 188, 46, 212),
    "nav-label-2": (54, 190, 140, 212),
    "nav-icon-3": (22, 240, 46, 264),
    "nav-label-3": (54, 242, 140, 264),
    "nav-icon-4": (22, 292, 46, 316),
    "nav-label-4": (54, 294, 170, 316),
    "bottom-icon": (22, 1128, 46, 1152),
    "bottom-label": (54, 1132, 120, 1152),
    "bottom2-icon": (22, 1172, 46, 1196),
    "bottom2-label": (54, 1172, 90, 1196),
    "bottom-warn-dot": (243, 1176, 259, 1192),
    "sidebar-active": (12, 1160, 266, 1210),
    # 设置导航
    "h1": (300, 100, 360, 130),
    "nav-active-block": (296, 154, 588, 240),
    "set-icon-0": (311, 180, 336, 205),
    "set-label-0": (345, 168, 430, 192),
    "set-hint-0": (345, 196, 440, 218),
    "set-icon-3": (311, 425, 336, 450),
    "set-label-3": (345, 415, 430, 440),
    "set-hint-3": (345, 442, 450, 464),
    "set-icon-5": (311, 580, 336, 605),
    "set-label-5": (345, 570, 470, 596),
    "set-hint-5": (345, 598, 500, 620),
    "set-warn-dot": (556, 595, 574, 613),
    # 内容页头
    "h2": (650, 95, 700, 132),
    "header-p1": (655, 148, 1350, 172),
    "header-p2": (655, 174, 1150, 198),
    # 模型卡
    "card-corner-tl": (655, 218, 680, 243),
    "card-border-top": (700, 217, 1500, 221),
    "ready-text": (680, 244, 790, 272),
    "cpu-icon": (680, 284, 702, 306),
    "hw-text": (704, 280, 1250, 306),
    "btn1-box": (1290, 253, 1455, 299),
    "btn1-icon": (1300, 264, 1326, 288),
    "btn1-text": (1330, 262, 1440, 288),
    "btn2-box": (1460, 253, 1580, 299),
    "btn2-icon": (1473, 264, 1498, 288),
    "btn2-text": (1502, 262, 1600, 288),
    "head-hair": (680, 323, 1580, 330),
    # 下载卡
    "dl-card": (680, 340, 1580, 462),
    "dl-icon": (700, 385, 730, 415),
    "dl-title": (740, 352, 1000, 378),
    "dl-line0": (740, 386, 1560, 410),
    "dl-line1": (740, 410, 1140, 434),
    "btn-primary": (1440, 378, 1560, 424),
    "btn-primary-icon": (1453, 388, 1478, 412),
    "btn-primary-text": (1480, 384, 1545, 412),
    # 手动区 / 底注 / 更多
    "manual-triangle": (680, 486, 696, 504),
    "manual-text": (697, 484, 1060, 506),
    "dir-text": (680, 536, 920, 562),
    "more-card": (652, 610, 1608, 694),
    "more-triangle": (680, 644, 697, 662),
    "more-text": (700, 634, 980, 662),
}

STEP = 0.25
PAD = 3


def best_shift(x0, y0, x1, y1):
    """返回区域内最佳 (mean_err, diff, dx, dy)：dx/dy 是让实际图对齐参考图所需的平移量。

    判据用**平均绝对误差**（对标量位移更敏感；严格差异像素数对双线性插值的模糊很敏感，
    会把 0.5 像素位移误判成更差）。
    """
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
