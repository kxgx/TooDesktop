"""逐区域差异归类（迁移后的整屏 vs 参考图，容差 0）。

把整屏差异按**互不重叠的元素区域**归类，输出每类的差异像素数与最大通道差，
用于逐屏迁移验收报告（文字 / 图标 / 圆弧 / 图片 / 实心块 / 1px 线 …）。

用法：python tools/classify-screen.py [out/settings-models-skia.png]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/settings-models-skia.png"
REF = ROOT / "docs/pixel-ref/settings-models-dark.png"

A = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(np.int16)
B = np.asarray(Image.open(REF).convert("RGB")).astype(np.int16)
D = np.abs(A - B).max(axis=2)
H, W = D.shape


def box(x0, y0, x1, y1):
    return (x0, y0, x1, y1)


# 互不重叠的区域表（设备像素）。每个像素只归入第一个命中的区域。
REGIONS = {
    # ---- 文字 ----
    "text:wordmark": box(70, 14, 162, 42),
    "text:breadcrumb": box(200, 12, 242, 40),
    "text:sidebar-nav": box(54, 84, 200, 316),
    "text:sidebar-bottom": box(54, 1130, 200, 1196),
    "text:h1": box(300, 100, 360, 130),
    "text:settings-nav": box(345, 160, 480, 620),
    "text:h2": box(650, 95, 700, 132),
    "text:header-p1": box(655, 148, 1600, 172),
    "text:header-p2": box(655, 174, 1150, 198),
    "text:ready": box(680, 244, 790, 272),
    "text:hw": box(704, 280, 1250, 306),
    "text:btn1": box(1330, 262, 1440, 288),
    "text:btn2": box(1502, 262, 1600, 288),
    "text:dl-title": box(740, 352, 1000, 378),
    "text:dl-line0": box(740, 386, 1560, 410),
    "text:dl-line1": box(740, 410, 1140, 434),
    "text:btn-primary": box(1480, 384, 1545, 412),
    "text:manual": box(697, 484, 1060, 506),
    "text:dir": box(680, 536, 920, 562),
    "text:more": box(700, 634, 1015, 662),
    # ---- 图标（lucide，24×24 viewBox）----
    "icon:help": box(1703, 14, 1728, 38),
    "icon:moon": box(1744, 15, 1768, 38),
    "icon:settings": box(1784, 15, 1808, 38),
    "icon:nav0": box(22, 84, 46, 108),
    "icon:nav1": box(22, 136, 46, 160),
    "icon:nav2": box(22, 188, 46, 212),
    "icon:nav3": box(22, 240, 46, 264),
    "icon:nav4": box(22, 292, 46, 316),
    "icon:bottom1": box(22, 1128, 46, 1152),
    "icon:bottom2": box(22, 1172, 46, 1196),
    "icon:setnav0": box(313, 183, 338, 208),
    "icon:setnav1": box(313, 264, 338, 289),
    "icon:setnav2": box(313, 346, 338, 371),
    "icon:setnav3": box(313, 427, 338, 452),
    "icon:setnav4": box(313, 508, 338, 533),
    "icon:setnav5": box(313, 589, 338, 614),
    "icon:cpu": box(680, 284, 702, 306),
    "icon:btn1": box(1300, 264, 1326, 288),
    "icon:btn2": box(1473, 264, 1498, 288),
    "icon:download": box(700, 385, 730, 415),
    "icon:btn-primary": box(1453, 388, 1478, 412),
    # ---- 图片 ----
    "image:brand": box(38, 14, 64, 40),
    # ---- 点 / 三角 ----
    "dot:status": box(1803, 13, 1811, 20),
    "dot:sidebar": box(243, 1176, 259, 1192),
    "dot:setnav": box(556, 595, 574, 613),
    "dot:pink": box(158, 28, 167, 37),
    "tri:manual": box(680, 486, 696, 504),
    "tri:more": box(680, 644, 697, 662),
    # ---- 卡片圆角（每卡 4 角，8×8 设备像素）----
    "arc:card-tl": box(655, 218, 672, 235),
    "arc:card-tr": box(1588, 218, 1605, 235),
    "arc:card-bl": box(655, 573, 672, 590),
    "arc:card-br": box(1588, 573, 1605, 590),
    "arc:dl-tl": box(683, 342, 700, 359),
    "arc:dl-tr": box(1559, 342, 1576, 359),
    "arc:dl-bl": box(683, 443, 700, 460),
    "arc:dl-br": box(1559, 443, 1576, 460),
    "arc:more-tl": box(655, 612, 672, 629),
    "arc:more-tr": box(1588, 612, 1605, 629),
    "arc:more-bl": box(655, 675, 672, 692),
    "arc:more-br": box(1588, 675, 1605, 692),
    "arc:primary-tl": box(1443, 381, 1453, 391),
    "arc:primary-tr": box(1547, 381, 1557, 391),
    "arc:primary-bl": box(1443, 412, 1453, 422),
    "arc:primary-br": box(1547, 412, 1557, 422),
    "arc:btn1-tl": box(1292, 255, 1301, 264),
    "arc:btn1-tr": box(1442, 255, 1451, 264),
    "arc:btn1-bl": box(1292, 287, 1301, 296),
    "arc:btn1-br": box(1442, 287, 1451, 296),
    "arc:btn2-tl": box(1462, 255, 1471, 264),
    "arc:btn2-tr": box(1567, 255, 1576, 264),
    "arc:btn2-bl": box(1462, 287, 1471, 296),
    "arc:btn2-br": box(1567, 287, 1576, 296),
    "arc:sidebar-active": box(11, 1164, 20, 1173),
    "arc:setnav-active": box(300, 402, 315, 417),
    "arc:focus-ring": box(292, 394, 592, 488),
    # ---- 1px 边框 / 分隔线（直线段，应恒为 0）----
    "line:appbar": box(0, 53, 2000, 55),
    "line:sidebar": box(278, 60, 280, 1240),
    "line:settings-nav": box(603, 60, 605, 1240),
    "line:head-hair": box(683, 324, 1576, 329),
    "border:card-top": box(672, 217, 1588, 221),
    "border:card-bottom": box(672, 586, 1588, 590),
    "border:dl-top": box(700, 341, 1559, 345),
    "border:dl-bottom": box(700, 456, 1559, 460),
    "border:btn1": box(1290, 262, 1455, 264),
    "border:btn2": box(1460, 262, 1580, 264),
    "border:more-top": box(672, 611, 1588, 615),
    "border:more-bottom": box(672, 687, 1588, 691),
}

categories = {}


def add(cat, n, mx):
    c = categories.setdefault(cat, [0, 0, 0])
    c[0] += n
    c[1] += 1
    c[2] = max(c[2], mx)


claimed = np.zeros((H, W), bool)
for name, (x0, y0, x1, y1) in REGIONS.items():
    reg = D[y0:y1, x0:x1]
    mask = (reg > 0) & ~claimed[y0:y1, x0:x1]
    n = int(mask.sum())
    mx = int(reg[mask].max()) if n else 0
    cat = name.split(":")[0]
    add(cat, n, mx)
    add(name, n, mx)
    claimed[y0:y1, x0:x1] |= mask

total = int((D > 0).sum())
print(f"actual={ACTUAL}")
print(f"整屏差异 {total} / {W*H}（{total/(W*H)*100:.4f}%）  最大通道差 {int(D.max())}")
print(f"\n{'类别':14s} {'差异':>7s} {'区域数':>5s} {'最大差':>6s}")
for cat in sorted(categories):
    if ":" in cat:
        continue
    n, k, mx = categories[cat]
    print(f"{cat:14s} {n:7d} {k:5d} {mx:6d}")
unclaimed = int(((D > 0) & ~claimed).sum())
print(f"{'(未归类)':14s} {unclaimed:7d} {1:5d} {0:6d}")

# 差异强度直方图（容差 0 下所有差异像素的通道最大差分布）
vals = D[D > 0]
buckets = [
    ("delta=1", int((vals == 1).sum())),
    ("delta=2-4", int(((vals >= 2) & (vals <= 4)).sum())),
    ("delta=5-16", int(((vals >= 5) & (vals <= 16)).sum())),
    ("delta=17-64", int(((vals >= 17) & (vals <= 64)).sum())),
    ("delta>64", int((vals > 64).sum())),
]
print("\n差异强度：" + "，".join(f"{k} {v}（{v/len(vals)*100:.1f}%）" for k, v in buckets))
print(f"最大通道差 {int(vals.max()) if len(vals) else 0}；差异像素 {len(vals)}")

print("\n明细（差异 > 0）：")
for name in REGIONS:
    n, _k, mx = categories[name]
    if n:
        print(f"  {name:24s} {n:5d}  max={mx}")
