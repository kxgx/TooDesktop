"""「配置向导」首屏逐区域差异归类（迁移后的整屏 vs 参考图，容差 0）。

区域表按 `docs/pixel-ref/wizard-dark.png`（2000×1250 设备像素）与
`apps/desktop-egui/out/wizard-dom.json` 的 DOM 矩形推导。
互不重叠的声明顺序有意义：先声明的区域先认领像素（文字 → 图标 → 圆弧 → 线 → 填充）。

用法：python tools/classify-screen-wizard.py [out/wizard-skia.png]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/wizard-skia.png"
REF = ROOT / "docs/pixel-ref/wizard-dark.png"

A = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(np.int16)
B = np.asarray(Image.open(REF).convert("RGB")).astype(np.int16)
D = np.abs(A - B).max(axis=2)
H, W = D.shape


def box(x0, y0, x1, y1):
    return (x0, y0, x1, y1)


REGIONS = {
    # ---- 文字（CSS×1.25；行盒上下留 2px 余量）----
    "text:wordmark": box(60, 10, 182, 45),
    "text:step-name-0": box(1116, 8, 1190, 45),
    "text:step-name-1": box(1276, 8, 1365, 45),
    "text:step-name-2": box(1452, 8, 1525, 45),
    "text:step-name-3": box(1612, 8, 1685, 45),
    "text:step-name-4": box(1772, 8, 1812, 45),
    "text:step-num-0": box(1085, 15, 1108, 39),
    "text:step-num-1": box(1245, 15, 1268, 39),
    "text:step-num-2": box(1421, 15, 1444, 39),
    "text:step-num-3": box(1581, 15, 1604, 39),
    "text:step-num-4": box(1741, 15, 1764, 39),
    "text:h1": box(520, 100, 835, 155),
    "text:lead": box(520, 156, 1015, 196),
    "text:way-title-0": box(534, 270, 620, 308),
    "text:way-hint-0": box(534, 312, 905, 344),
    "text:way-title-1": box(1018, 270, 1130, 308),
    "text:way-hint-1": box(1018, 312, 1360, 344),
    "text:hw": box(545, 384, 1020, 415),
    "text:skip": box(46, 1194, 160, 1230),
    "text:next": box(1860, 1194, 1912, 1230),
    # ---- 图标（lucide SVG，22/13/14 CSS）----
    "icon:way-cpu": box(533, 229, 576, 271),
    "icon:way-cloud": box(1015, 229, 1058, 271),
    "icon:hw-cpu": box(519, 386, 542, 410),
    "icon:arrow": box(1914, 1200, 1938, 1225),
    # ---- 图片（品牌图标 24 CSS = 30 设备像素）----
    "image:brand": box(24, 11, 57, 43),
    # ---- 圆弧（圆角 / 步标圆环 / 主按钮圆角）----
    "arc:step-mark-0": box(1078, 8, 1114, 45),
    "arc:step-mark-1": box(1238, 8, 1274, 45),
    "arc:step-mark-2": box(1414, 8, 1450, 45),
    "arc:step-mark-3": box(1574, 8, 1610, 45),
    "arc:step-mark-4": box(1734, 8, 1770, 45),
    "arc:way0-tl": box(524, 214, 542, 232),
    "arc:way0-tr": box(976, 214, 994, 232),
    "arc:way0-bl": box(524, 345, 542, 363),
    "arc:way0-br": box(976, 345, 994, 363),
    "arc:way1-tl": box(1007, 214, 1025, 232),
    "arc:way1-tr": box(1457, 214, 1476, 232),
    "arc:way1-bl": box(1007, 345, 1025, 363),
    "arc:way1-br": box(1457, 345, 1476, 363),
    "arc:primary-tl": box(1839, 1192, 1851, 1204),
    "arc:primary-tr": box(1949, 1192, 1961, 1204),
    "arc:primary-bl": box(1839, 1222, 1851, 1234),
    "arc:primary-br": box(1949, 1222, 1961, 1234),
    # ---- 1px 线 ----
    "line:head-border": box(0, 53, 2000, 56),
    "line:foot-border": box(0, 1173, 2000, 1176),
    "line:step-sep-1": box(1196, 24, 1234, 30),
    "line:step-sep-2": box(1372, 24, 1410, 30),
    "line:step-sep-3": box(1532, 24, 1570, 30),
    "line:step-sep-4": box(1692, 24, 1730, 30),
    # ---- 实心块（最后认领，兜底卡片/按钮内部）----
    "fill:way0": box(525, 215, 993, 362),
    "fill:way1": box(1008, 215, 1475, 362),
    "fill:primary": box(1840, 1193, 1960, 1233),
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
