"""「石头剪刀布」游戏屏逐类别差异统计（对比 docs/pixel-ref/rps-dark.png，容差 0）。

区域表由 `apps/desktop-egui/out/rps-dom.json`（Chromium 实测 DOM）按 125% 换算成设备像素，
分类：text 文字 / icon 图标 / image 手势位图 / border 直线边框 / arc 圆角与圆弧 / other。

用法：python tools/classify-rps.py [out/rps.png]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/rps.png"
REF = ROOT / "docs/pixel-ref/rps-dark.png"

a = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(np.int64)
b = np.asarray(Image.open(REF).convert("RGB")).astype(np.int64)
delta = np.abs(a - b).max(axis=2)
diff = delta > 0

# ---- 文本（设备像素；DOM CSS 盒 ×1.25 后外扩 1px）----
TEXTS = {
    "title 猜拳": (43, 433, 79, 461),
    "round 第 1 局": (88, 436, 129, 458),
    "you 你": (104, 471, 122, 496),
    "score-0": (133, 467, 153, 500),
    "colon :": (165, 471, 172, 496),
    "score-1": (184, 467, 204, 500),
    "tuling 图零零": (216, 471, 261, 496),
    "choosing 选一个手势": (43, 512, 122, 539),
    "move 石头": (124, 569, 160, 597),
    "kbd 1": (294, 572, 305, 595),
    "move 剪刀": (124, 651, 160, 680),
    "kbd 2": (294, 654, 305, 677),
    "move 布": (124, 733, 143, 762),
    "kbd 3": (294, 736, 305, 760),
    "foot Esc 退出": (43, 795, 94, 819),
    "foot 1 / 2 / 3 出拳": (249, 795, 322, 819),
}

# ---- 其他元素 ----
ICON = {"icon X": (292, 437, 313, 458)}
IMAGES = {
    "image 石头": (62, 559, 111, 608),
    "image 剪刀": (62, 641, 111, 690),
    "image 布": (62, 723, 111, 772),
}

# 面板：设备矩形 [25,415]-[340,835]，圆角 18 CSS = 22.5 设备
PANEL_BOX = (25, 415, 340, 835)
PANEL_R = 23
# 出拳按钮边框盒（Chromium 整设备像素吸附后的实测值）
BUTTON_BOXES = [(45, 546, 320, 621), (45, 628, 320, 703), (45, 711, 320, 785)]
BUTTON_R = 13


def arc_boxes(x0, y0, x1, y1, r):
    return [
        (x0, y0, x0 + r, y0 + r),
        (x1 - r, y0, x1, y0 + r),
        (x0, y1 - r, x0 + r, y1),
        (x1 - r, y1 - r, x1, y1),
    ]


def line_boxes(x0, y0, x1, y1, r):
    """去掉四角后的 1 设备像素边框条。"""
    return [
        (x0 + r, y0, x1 - r, y0 + 1),
        (x0 + r, y1 - 1, x1 - r, y1),
        (x0, y0 + r, x0 + 1, y1 - r),
        (x1 - 1, y0 + r, x1, y1 - r),
    ]


def mask_of(boxes):
    m = np.zeros_like(diff)
    for x0, y0, x1, y1 in boxes:
        m[y0:y1, x0:x1] = True
    return m


CATEGORIES = [
    ("image", mask_of(list(IMAGES.values()))),
    ("icon", mask_of(list(ICON.values()))),
    ("text", mask_of(list(TEXTS.values()))),
    (
        "arc",
        mask_of(
            arc_boxes(*PANEL_BOX, PANEL_R)
            + sum((arc_boxes(*b, BUTTON_R) for b in BUTTON_BOXES), [])
        ),
    ),
    (
        "border",
        mask_of(
            line_boxes(*PANEL_BOX, PANEL_R)
            + sum((line_boxes(*b, BUTTON_R) for b in BUTTON_BOXES), [])
        ),
    ),
]

print(f"actual={ACTUAL}")
print(f"ref={REF}")
print(f"差异 {int(diff.sum())} / {diff.size}（{diff.sum() / diff.size * 100:.4f}%），最大通道差 {int(delta.max())}\n")

claimed = np.zeros_like(diff)
print(f"{'类别':10s} {'差异':>7s} {'区域':>7s} {'最大差':>7s}")
for name, m in CATEGORIES:
    sub = diff & m & ~claimed
    n = int(sub.sum())
    area = int(m.sum())
    mx = int(delta[sub].max()) if n else 0
    claimed |= m
    print(f"{name:10s} {n:7d} {area:7d} {mx:7d}")
other = diff & ~claimed
print(f"{'未归类':10s} {int(other.sum()):7d} {int((~claimed).sum()):7d} {int(delta[other].max()) if other.any() else 0:7d}")

print("\n差异强度直方图（全屏）：")
edges = [2, 3, 5, 9, 17, 33, 65, 129, 256]
prev = 1
for e in edges:
    n = int(((delta >= prev) & (delta < e) & diff).sum())
    hi = e - 1 if e - 1 >= prev else prev
    print(f"  delta {prev:3d}..{hi:3d}: {n}")
    prev = e

print("\n逐文本区域差异（>0 才列出）：")
for name, (x0, y0, x1, y1) in TEXTS.items():
    sub = diff[y0:y1, x0:x1]
    if sub.any():
        print(f"  {name:22s} {int(sub.sum()):5d}  max={int(delta[y0:y1, x0:x1].max())}")

print("\n逐图元差异（>0 才列出）：")
for name, box in {**ICON, **IMAGES}.items():
    x0, y0, x1, y1 = box
    sub = diff[y0:y1, x0:x1]
    if sub.any():
        print(f"  {name:16s} {int(sub.sum()):5d}  max={int(delta[y0:y1, x0:x1].max())}")
