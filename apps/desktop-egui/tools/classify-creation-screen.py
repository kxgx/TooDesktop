"""「AI 创作画布」逐区域差异归类（迁移后 Skia 整屏 vs Electron 参考图，容差 0）。

非重叠区域，按“文字 → 图标 → 边框 → 线 → 圆弧 → 图片 → 点阵 → 未归类”的顺序归属。
像素坐标全部是设备像素（2000×1250，125% DPI）。

用法：python tools/classify-creation-screen.py [out/creation-canvas.png]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/creation-canvas.png"
REF = ROOT / "docs/pixel-ref/creation-canvas-dark.png"

A = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(np.int16)
B = np.asarray(Image.open(REF).convert("RGB")).astype(np.int16)
D = np.abs(A - B).max(axis=2)
H, W = D.shape


def box(x0, y0, x1, y1):
    return (int(round(x0 * 1.25)), int(round(y0 * 1.25)), int(round(x1 * 1.25)), int(round(y1 * 1.25)))


TEXT = [
    (56, 10, 132, 33), (162, 10, 260, 36), (402, 10, 440, 33),
    (43, 60, 90, 90), (43, 102, 90, 132), (43, 144, 140, 174),
    (43, 186, 120, 216), (43, 228, 140, 258),
    (17, 286, 60, 318), (41, 324, 130, 355), (42, 895, 120, 925), (42, 928, 100, 958),
    (301, 155, 352, 180), (297, 190, 425, 222), (591, 120, 640, 150),
    (675, 215, 715, 245), (770, 284, 816, 306), (921, 142, 975, 174),
    (989, 230, 1030, 260), (675, 82, 700, 110),
    (469, 332, 522, 360), (539, 332, 630, 360), (890, 332, 918, 360),
    (475, 410, 525, 438), (560, 400, 592, 425), (632, 400, 662, 425),
    (469, 452, 760, 490), (469, 540, 660, 568),
    (491, 580, 560, 608), (687, 580, 715, 608), (766, 580, 800, 608),
    (856, 580, 910, 608), (469, 618, 547, 644), (898, 618, 918, 644),
    (1477, 925, 1510, 950),
]
ICONS = [
    # 顶栏
    (1364, 13, 1382, 30), (1397, 13.6, 1413, 30.4), (1429, 13.6, 1445, 30.4),
    # 侧栏
    (18, 68, 36, 86), (18, 110, 36, 128), (18, 152, 36, 170), (18, 194, 36, 212),
    (18, 236, 36, 254), (18, 906, 35, 922), (18, 939, 35, 955),
    (183, 294, 198, 310), (18, 332.5, 34, 348.5),
    # 节点 header / 空态
    (283, 160.5, 298, 175), (573, 126.5, 588, 141.5), (903, 150.5, 918, 165.5),
    (682, 191.6, 706, 215.6), (996, 206.6, 1020, 230.6),
    # 连接柄 Plus
    (473.2, 222.8, 489.2, 238.8), (819.2, 207.85, 835.2, 223.85), (1117.2, 222.85, 1133.2, 238.85),
    # 节点工具条
    (659, 89.2, 674, 104.2), (714, 89.2, 729, 104.2),
    # 合成器
    (637.788, 341.8, 652, 357), (871.4, 340.8, 887, 356),
    (491.8, 388.8, 513.8, 410.8), (515, 380.6, 529, 394.6),
    (567.3, 388.55, 582.3, 403.55), (639.3, 388.55, 654.3, 403.55),
    (474.6, 587.6, 490.6, 603.6), (635.688, 588.6, 649, 602), (670.088, 587.6, 686.088, 603.6),
    (715.413, 588.6, 729, 602), (749.813, 587.6, 765.813, 603.6), (799.4, 588.6, 813, 602),
    (837.2, 587.6, 853.2, 603.6),
    # 画布工具条
    (252.3, 932.7, 271.3, 951.7), (292.3, 933.7, 309.3, 950.7), (322.3, 933.7, 339.3, 950.7),
    (361.8, 934.2, 377.8, 950.2), (391.8, 934.2, 407.8, 950.2), (421.8, 934.2, 437.8, 950.2),
    (460.3, 933.7, 477.3, 950.7),
    # 缩放控件
    (1452.2, 935.2, 1468.2, 951.2), (1520.2, 935.2, 1536.2, 951.2), (1559.2, 935.2, 1575.2, 951.2),
]
IMAGE = [(29, 10, 53, 34)]
# 方框边框：整盒（分类器取 3 设备像素宽的环带）
BORDER_BOXES = [
    (284, 182, 468, 279.6), (574, 148, 814, 283.7), (904, 172, 1112, 289.7),
    (650.2, 81.4, 737.8, 112.0), (454, 320, 934, 662.4),
    (470.8, 374.8, 534.8, 438.8), (542.8, 374.8, 606.8, 438.8),
    (614.8, 374.8, 678.8, 438.8), (827.2, 579.6, 917.2, 611.6),
    (244, 924.4, 486.6, 960), (1442.4, 925.4, 1585, 961),
    (9, 324, 214.2, 357), (9, 184, 214.2, 222),
    (470.8, 570.8, 917.2, 571.6),
]
# 1 物理像素线
LINES = [
    (0, 43.2, 1600, 44), (223.2, 44, 224, 1000),
    (280.8, 934.7, 281.8, 949.7), (349.8, 934.7, 350.8, 949.7),
    (448.8, 934.7, 449.8, 949.7), (1547.2, 935.7, 1548.2, 950.7),
    (470.8, 570.8, 917.2, 571.6),
    (659.487, 579.6, 660.287, 611.6), (739.213, 579.6, 740.013, 611.6),
]
# 圆弧 / 圆角：取各按钮/焦点环外接盒（在文字/图标之后归属）
ARCS = [
    (5.8, 180.8, 217.4, 225.2), (247.8, 928.2, 275.8, 956.2),
    (286.8, 928.2, 314.8, 956.2), (415.8, 928.2, 443.8, 956.2),
    (542.8, 374.8, 606.8, 438.8), (614.8, 374.8, 678.8, 438.8),
    (827.2, 579.6, 917.2, 611.6), (512, 377.6, 532, 397.6),
    (9, 324, 214.2, 357), (9, 184, 214.2, 222),
]

categories = {}


def add(cat, n, mx):
    c = categories.setdefault(cat, [0, 0])
    c[0] += n
    c[1] = max(c[1], mx)


claimed = np.zeros((H, W), bool)
detail = {}


def claim(cat, name, region):
    x0, y0, x1, y1 = region
    x0, y0 = max(0, x0), max(0, y0)
    x1, y1 = min(W, x1), min(H, y1)
    mask = (D[y0:y1, x0:x1] > 0) & ~claimed[y0:y1, x0:x1]
    n = int(mask.sum())
    mx = int(D[y0:y1, x0:x1][mask].max()) if n else 0
    claimed[y0:y1, x0:x1] |= mask
    add(cat, n, mx)
    detail[name] = (cat, n, mx)


# 1) 文字
for i, r in enumerate(TEXT):
    claim("text", f"text{i}", box(*r))
# 2) 图标
for i, r in enumerate(ICONS):
    claim("icon", f"icon{i}", box(*r))
# 3) 图片
for i, r in enumerate(IMAGE):
    claim("image", f"image{i}", box(*r))
# 4) 方框边框（3 设备像素环带）
for i, (x0, y0, x1, y1) in enumerate(BORDER_BOXES):
    X0, Y0, X1, Y1 = box(x0, y0, x1, y1)
    for r in [
        (X0, Y0, X1, min(Y0 + 3, Y1)), (X0, max(Y1 - 3, Y0), X1, Y1),
        (X0, Y0, min(X0 + 3, X1), Y1), (max(X1 - 3, X0), Y0, X1, Y1),
    ]:
        claim("border", f"border{i}", r)
# 5) 直线
for i, (x0, y0, x1, y1) in enumerate(LINES):
    X0, Y0, X1, Y1 = box(x0, y0, x1, y1)
    claim("line", f"line{i}", (X0, Y0, max(X1, X0 + 1), max(Y1, Y0 + 1)))
# 6) 圆弧 / 圆角
for i, r in enumerate(ARCS):
    claim("arc", f"arc{i}", box(*r))
# 7) 点阵（按 4 个亚像素相位的 3×3 block）
dot_mask = np.zeros((H, W), bool)
for row in range(42):
    for col in range(63):
        cx = 294.375 + 27.5 * col
        cy = 69.375 + 27.5 * row
        x0 = int(np.floor(cx)) - (1 if col % 2 == 0 else 0) - 1
        y0 = int(np.floor(cy)) - (1 if row % 2 == 0 else 0) - 1
        dot_mask[max(0, y0):min(H, y0 + 5), max(0, x0):min(W, x0 + 5)] = True
mask = dot_mask & (D > 0) & ~claimed
n = int(mask.sum())
mx = int(D[mask].max()) if n else 0
add("dot", n, mx)
claimed |= dot_mask

unclaimed = (D > 0) & ~claimed
add("unclaimed", int(unclaimed.sum()), int(D[unclaimed].max()) if unclaimed.any() else 0)

total = int((D > 0).sum())
print(f"actual={ACTUAL}")
print(f"整屏差异 {total} / {W * H}（{total / (W * H) * 100:.4f}%）  最大通道差 {int(D.max())}")
print(f"\n{'类别':12s} {'差异':>7s} {'最大差':>7s}")
for cat in ["text", "icon", "image", "border", "line", "arc", "dot", "unclaimed"]:
    n, mx = categories.get(cat, [0, 0])
    print(f"{cat:12s} {n:7d} {mx:7d}")
vals = D[D > 0]
print("\n差异强度：" + "，".join(
    f"{label} {int(((vals >= lo) & (vals <= hi)).sum())}" for label, lo, hi in
    [("delta=1", 1, 1), ("delta=2-4", 2, 4), ("delta=5-16", 5, 16), ("delta=17-64", 17, 64), ("delta>64", 65, 255)]
))
print("\n明细（差异 > 0）：")
for name, (cat, n, mx) in sorted(detail.items(), key=lambda kv: -kv[1][1]):
    if n:
        print(f"  {name:12s} {cat:10s} {n:5d} max={mx}")
