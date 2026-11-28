"""逐区域差异归类（「设置 → 运行方式」整屏 vs 参考图，容差 0）。

与 `classify-screen.py`（设置→模型）同法：把差异按**互不重叠的元素区域**归类，
输出每类的差异像素数与最大通道差，用于本屏迁移验收报告。

区域坐标是**设备像素**（2000×1250 = 1600×1000 CSS @125%），由
`out/reference-geometry-runtime.json` 的 DOM 矩形 ×1.25 得到（文字块用墨迹盒）。

用法：python tools/classify-screen-runtime.py [out/settings-runtime.png]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/settings-runtime.png"
REF = ROOT / "docs/pixel-ref/settings-runtime-dark.png"

A = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(np.int16)
B = np.asarray(Image.open(REF).convert("RGB")).astype(np.int16)
D = np.abs(A - B).max(axis=2)
H, W = D.shape


def box(x0, y0, x1, y1):
    return (x0, y0, x1, y1)


# 互不重叠的区域表（设备像素）。每个像素只归入第一个命中的区域。
REGIONS = {
    # ---- 文字 ----
    "text:wordmark": box(70, 14, 162, 44),
    "text:breadcrumb": box(200, 12, 242, 40),
    "text:sidebar-nav": box(54, 84, 200, 316),
    "text:sidebar-bottom": box(54, 1130, 200, 1196),
    "text:h1": box(300, 95, 430, 132),
    "text:settings-nav": box(345, 168, 540, 632),
    "text:h2": box(650, 94, 790, 136),
    "text:header-p": box(650, 140, 1600, 175),
    "text:card-title": box(680, 218, 765, 255),
    "text:reset": box(1440, 222, 1572, 252),
    "text:way-local": box(693, 331, 740, 365),
    "text:way-local-hint": box(693, 373, 1016, 400),
    "text:way-online": box(1147, 331, 1250, 365),
    "text:way-online-hint": box(1147, 373, 1436, 400),
    "text:summary-strong": box(740, 455, 915, 487),
    "text:summary-small": box(740, 486, 1260, 513),
    "text:summary-button": box(1438, 471, 1520, 498),
    "text:advanced": box(699, 549, 1062, 583),
    "text:perm-h3": box(680, 610, 810, 643),
    "text:perm-note": box(680, 653, 1284, 685),
    "text:persona0": box(698, 714, 960, 776),
    "text:persona1": box(998, 714, 1270, 776),
    "text:persona2": box(1298, 714, 1570, 776),
    "text:local-only": box(680, 787, 1060, 816),
    # ---- 图标（lucide，24×24 viewBox）----
    "icon:appbar-help": box(1703, 14, 1728, 38),
    "icon:appbar-moon": box(1744, 15, 1768, 38),
    "icon:appbar-settings": box(1784, 15, 1808, 38),
    "icon:sidebar-nav": box(22, 80, 48, 320),
    "icon:sidebar-bottom": box(22, 1128, 48, 1200),
    "icon:settings-nav": box(308, 155, 342, 700),
    "icon:card-reset": box(1418, 224, 1448, 252),
    "icon:way-cpu": box(690, 288, 735, 328),
    "icon:way-cloud": box(1145, 288, 1185, 328),
    "icon:summary-dashed": box(700, 470, 732, 500),
    "icon:summary-arrow": box(1520, 472, 1546, 498),
    # ---- 图片 ----
    "image:brand": box(36, 12, 66, 42),
    # ---- 点 / 三角 ----
    "dot:appbar-status": box(1803, 12, 1811, 21),
    "dot:sidebar": box(243, 1176, 258, 1193),
    "dot:settings-nav": box(556, 595, 573, 612),
    "dot:pink": box(157, 28, 167, 37),
    "tri:advanced": box(682, 556, 696, 578),
    # ---- 卡片圆角（每卡 4 角，17×17 设备像素）----
    "arc:card-tl": box(654, 191, 673, 210),
    "arc:card-tr": box(1587, 191, 1606, 210),
    "arc:card-bl": box(654, 842, 673, 861),
    "arc:card-br": box(1587, 842, 1606, 861),
    "arc:way0-tl": box(683, 273, 700, 290),
    "arc:way0-tr": box(1106, 273, 1123, 290),
    "arc:way0-bl": box(683, 403, 700, 420),
    "arc:way0-br": box(1106, 403, 1123, 420),
    "arc:way1-tl": box(1137, 273, 1154, 290),
    "arc:way1-tr": box(1558, 273, 1577, 290),
    "arc:way1-bl": box(1137, 403, 1154, 420),
    "arc:way1-br": box(1558, 403, 1577, 420),
    "arc:summary-tl": box(683, 440, 700, 457),
    "arc:summary-tr": box(1559, 440, 1577, 458),
    "arc:summary-bl": box(683, 513, 700, 530),
    "arc:summary-br": box(1559, 513, 1577, 531),
    "arc:sumbtn-tl": box(1426, 463, 1444, 481),
    "arc:sumbtn-tr": box(1540, 463, 1558, 481),
    "arc:sumbtn-bl": box(1426, 489, 1444, 507),
    "arc:sumbtn-br": box(1540, 489, 1558, 507),
    "arc:nav-active-tl": box(296, 154, 314, 172),
    "arc:nav-active-tr": box(574, 154, 592, 172),
    "arc:nav-active-bl": box(296, 222, 314, 240),
    "arc:nav-active-br": box(574, 222, 592, 240),
    "arc:sidebar-active-tl": box(11, 1163, 20, 1172),
    "arc:sidebar-active-br": box(264, 1201, 273, 1210),
    "arc:persona0-tl": box(683, 700, 700, 717),
    "arc:persona0-tr": box(956, 700, 973, 717),
    "arc:persona0-bl": box(683, 773, 700, 790),
    "arc:persona0-br": box(956, 773, 973, 790),
    "arc:persona1-tl": box(985, 700, 1002, 717),
    "arc:persona1-tr": box(1258, 700, 1275, 717),
    "arc:persona1-bl": box(985, 773, 1002, 790),
    "arc:persona1-br": box(1258, 773, 1275, 790),
    "arc:persona2-tl": box(1287, 700, 1304, 717),
    "arc:persona2-tr": box(1560, 700, 1577, 717),
    "arc:persona2-bl": box(1287, 773, 1304, 790),
    "arc:persona2-br": box(1560, 773, 1577, 790),
    # ---- 1px 边框 / 分隔线（直线段，应恒为 0）----
    "line:appbar": box(0, 53, 2000, 56),
    "line:sidebar": box(278, 60, 280, 1240),
    "line:settings-nav": box(603, 60, 605, 1240),
    "border:card-top": box(690, 191, 1570, 195),
    "border:card-bottom": box(690, 857, 1570, 861),
    "border:card-left": box(654, 210, 658, 840),
    "border:card-right": box(1601, 210, 1605, 840),
    "border:way0-top": box(700, 272, 1106, 276),
    "border:way0-bottom": box(700, 418, 1106, 422),
    "border:way0-left": box(682, 290, 686, 403),
    "border:way0-right": box(1119, 290, 1123, 403),
    "border:way1-top": box(1154, 272, 1574, 276),
    "border:way1-bottom": box(1154, 418, 1574, 422),
    "border:way1-left": box(1136, 290, 1140, 403),
    "border:way1-right": box(1574, 290, 1578, 403),
    "border:summary-top": box(700, 439, 1574, 443),
    "border:summary-bottom": box(700, 528, 1574, 532),
    "border:summary-left": box(682, 457, 686, 513),
    "border:summary-right": box(1574, 457, 1578, 513),
    "border:sumbtn-top": box(1442, 464, 1542, 468),
    "border:sumbtn-bottom": box(1442, 502, 1542, 506),
    "border:sumbtn-left": box(1428, 479, 1432, 491),
    "border:sumbtn-right": box(1552, 479, 1556, 491),
    "border:persona0-top": box(700, 698, 956, 702),
    "border:persona0-bottom": box(700, 788, 956, 792),
    "border:persona0-left": box(682, 717, 686, 773),
    "border:persona0-right": box(969, 717, 973, 773),
    "border:persona1-top": box(1002, 698, 1258, 702),
    "border:persona1-bottom": box(1002, 788, 1258, 792),
    "border:persona1-left": box(984, 717, 988, 773),
    "border:persona1-right": box(1271, 717, 1275, 773),
    "border:persona2-top": box(1304, 698, 1560, 702),
    "border:persona2-bottom": box(1304, 788, 1560, 792),
    "border:persona2-left": box(1286, 717, 1290, 773),
    "border:persona2-right": box(1572, 717, 1576, 773),
    # ---- 填充（已被文字/图标/边框占用的像素不重复计）----
    "fill:way0": box(690, 280, 1110, 410),
    "fill:way1": box(1145, 280, 1560, 410),
    "residual:summary": box(690, 445, 1570, 525),
    "fill:persona1": box(990, 705, 1270, 785),
    "residual:card": box(660, 200, 1600, 850),
}

CATEGORY_ORDER = ["text", "icon", "image", "dot", "tri", "arc", "border", "line", "fill", "residual"]
categories = {}


def add(cat, n, mx):
    c = categories.setdefault(cat, [0, 0, 0])
    c[0] += n
    c[1] += 1
    c[2] = max(c[2], mx)


claimed = np.zeros((H, W), bool)
per_region = {}
for name, (x0, y0, x1, y1) in REGIONS.items():
    reg = D[y0:y1, x0:x1]
    mask = (reg > 0) & ~claimed[y0:y1, x0:x1]
    n = int(mask.sum())
    mx = int(reg[mask].max()) if n else 0
    cat = name.split(":")[0]
    add(cat, n, mx)
    per_region[name] = (n, mx)
    claimed[y0:y1, x0:x1] |= reg > 0

total = int((D > 0).sum())
print(f"actual={ACTUAL}")
print(f"ref={REF}")
print(f"整屏差异 {total} / {W*H}（{total/(W*H)*100:.4f}%）  最大通道差 {int(D.max())}")
print(f"\n{'类别':10s} {'差异':>7s} {'区域数':>5s} {'最大差':>6s}")
for cat in CATEGORY_ORDER:
    n, k, mx = categories.get(cat, (0, 0, 0))
    print(f"{cat:10s} {n:7d} {k:5d} {mx:6d}")
unclaimed_mask = (D > 0) & ~claimed
print(f"{'(未归类)':10s} {int(unclaimed_mask.sum()):7d} {1:5d} {int(D[unclaimed_mask].max()) if unclaimed_mask.any() else 0:6d}")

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

print("\n明细（差异 > 0，按差异像素数降序）：")
for name in sorted(per_region, key=lambda k: -per_region[k][0]):
    n, mx = per_region[name]
    if n:
        print(f"  {name:28s} {n:6d}  max={mx}")
unclaimed_ys, unclaimed_xs = np.nonzero(unclaimed_mask)
if len(unclaimed_xs):
    print(f"\n未归类包围盒：({unclaimed_xs.min()}, {unclaimed_ys.min()})-({unclaimed_xs.max()}, {unclaimed_ys.max()})")
