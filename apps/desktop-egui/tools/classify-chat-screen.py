"""逐区域差异归类（聊天屏 Skia 迁移：实际渲染 vs 参考图，容差 0）。

把整屏差异按**互不重叠的元素区域**归类，输出每类的差异像素数与最大通道差。
区域表按聊天屏布局（1600×1000 CSS @125% = 2000×1250 设备像素）重建；
每个像素只归入第一个命中的区域，未命中进「未归类」。

用法：python tools/classify-chat-screen.py [out/chat-skia.png]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/chat-skia.png"
REF = ROOT / "docs/pixel-ref/chat-dark.png"

A = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(np.int16)
B = np.asarray(Image.open(REF).convert("RGB")).astype(np.int16)
D = np.abs(A - B).max(axis=2)
H, W = D.shape

REGIONS = {}


def box(x0, y0, x1, y1):
    return (int(round(x0)), int(round(y0)), int(round(x1)), int(round(y1)))


def css(x0, y0, x1, y1):
    """CSS 坐标 → 设备像素包围盒。"""
    return box(x0 * 1.25, y0 * 1.25, x1 * 1.25, y1 * 1.25)


def add(name, rect):
    REGIONS[name] = rect


# ---- 文字（互不重叠；按参考图 DOM/行盒实测）----
add("text:wordmark", css(54, 10, 128, 33))
add("text:breadcrumb", css(162, 9, 194, 33))
for i, (y0, y1) in enumerate([(66, 87), (108, 129), (150, 171), (192, 213), (234, 255)]):
    add(f"text:nav-label-{i}", css(44, y0, 110, y1))
add("text:sidebar-bottom", css(43, 904, 98, 925))
add("text:sidebar-bottom2", css(43, 937, 74, 958))
add("text:status", css(281, 80, 345, 101))
add("text:mic", css(615, 921, 705, 945))
add("text:stop", css(769, 921, 803, 945))
add("text:h2", css(1178, 77, 1228, 102))
add("text:presence", css(1191, 107, 1245, 128))
add("text:permission", css(1430, 90, 1470, 112))
add("text:setup-text", css(1177, 154, 1288, 175))
add("text:setup-dl", css(1363, 154, 1438, 175))
add("text:setup-cfg", css(1462, 154, 1562, 175))
add("text:time1", css(1346, 214, 1402, 234))
add("text:time2", css(1346, 482, 1402, 502))
add("text:msg-a1", css(1231, 259, 1416, 282))
add("text:msg-u1", css(1385, 312, 1557, 336))
add("text:msg-a2", css(1231, 365, 1332, 388))
add("text:msg-a3-0", css(1231, 410, 1500, 433))
add("text:msg-a3-1", css(1231, 434, 1277, 457))
add("text:msg-u2", css(1301, 527, 1557, 550))
add("text:msg-a4-0", css(1231, 580, 1500, 603))
add("text:msg-a4-1", css(1231, 603, 1445, 627))
add("text:placeholder", css(1189, 910, 1336, 934))
add("text:composer-small", css(1180, 953, 1355, 973))

# ---- 图标 / 图像 ----
add("image:brand", box(34, 10, 68, 44))
add("icon:help", box(1703, 14, 1728, 38))
add("icon:moon", box(1744, 15, 1768, 38))
add("icon:appbar-settings", box(1784, 15, 1808, 38))
for i in range(5):
    y = 58.0 + 42.0 * i
    add(f"icon:nav-{i}", css(17, y + 9, 37, y + 29))
add("icon:bottom-1", css(17, 904, 37, 924))
add("icon:bottom-2", css(17, 937, 37, 957))
add("dot:sidebar-warn", css(196, 943, 205, 952))
add("icon:name-chevron", css(1229, 81, 1249, 101))
add("dot:presence", css(1179, 114, 1189, 123))
add("icon:perm", css(1412, 92, 1430, 110))
add("icon:perm-chevron", css(1470, 93, 1486, 109))
add("icon:header-settings", css(1509, 91, 1529, 111))
add("icon:header-trash", css(1548, 91, 1568, 111))
add("dot:status", css(266, 86, 276, 96))
add("icon:dock-mic", css(590, 924, 610, 944))
add("icon:dock-stop", css(752, 925, 768, 941))
add("icon:composer-mic", css(1496, 914, 1516, 934))
add("icon:send-arrow", css(1536, 914, 1556, 934))
add("image:avatar-1", css(1177, 258, 1212, 293))
add("image:avatar-2", css(1177, 364, 1212, 399))
add("image:avatar-3", css(1177, 602, 1212, 637))

# ---- 圆弧 / 胶囊端帽（每处两/四个小框）----
for name, (x0, y0, x1, y1), r in [
    ("arc:stage", (240, 60, 1148, 984), 16),
    ("arc:chat-panel", (1164, 60, 1584, 984), 16),
    ("arc:composer", (1176.8, 898.1, 1571.2, 948.7), 16),
]:
    for sx, sy in [(1, 1), (-1, 1), (1, -1), (-1, -1)]:
        cx = x0 if sx > 0 else x1
        cy = y0 if sy > 0 else y1
        add(
            f"{name}{'-tl' if (sx, sy) == (1, 1) else '-tr' if (sx, sy) == (-1, 1) else '-bl' if (sx, sy) == (1, -1) else '-br'}",
            css(cx - r - 3, cy - r - 3, cx + r + 3, cy + r + 3),
        )

for name, (x0, y0, w, h), r in [
    ("arc:bubble-a1", (1218.8, 250.9, 210.0, 41.1), 12),
    ("arc:bubble-u1", (1373.2, 304.0, 196.0, 41.1), 12),
    ("arc:bubble-a2", (1218.8, 357.1, 126.0, 41.1), 12),
    ("arc:bubble-a3", (1218.8, 402.2, 304.5, 64.2), 12),
    ("arc:bubble-u2", (1289.2, 518.9, 280.0, 41.1), 12),
    ("arc:bubble-a4", (1218.8, 572.0, 304.5, 64.2), 12),
]:
    for tag, (cx, cy) in [
        ("tl", (x0, y0)),
        ("tr", (x0 + w, y0)),
        ("bl", (x0, y0 + h)),
        ("br", (x0 + w, y0 + h)),
    ]:
        add(f"{name}-{tag}", css(cx - r - 3, cy - r - 3, cx + r + 3, cy + r + 3))

for name, x0, y0, x1, y1 in [
    ("arc:status-pill", 256, 76, 355, 106),
    ("arc:dock", 560.9, 904, 827.1, 964),
    ("arc:mic", 568.9, 912, 724.5, 956),
    ("arc:stop", 734.5, 912, 819.1, 956),
    ("arc:permission", 1404.6, 86.8, 1495.2, 114.8),
]:
    h = y1 - y0
    add(f"{name}-l", css(x0 - 2, y0 - 2, x0 + h * 0.6, y1 + 2))
    add(f"{name}-r", css(x1 - h * 0.6, y0 - 2, x1 + 2, y1 + 2))
add("arc:sidebar-active", css(9, 100, 214.2, 138))
add("arc:focus-ring", css(5.8, 96.8, 217.4, 141.2))
add("arc:send", css(1528.4, 905.9, 1564.4, 941.9))

# ---- 1px 线 / 直边（应恒为 0）----
add("line:appbar", box(0, 53, 2000, 56))
add("line:sidebar", box(278, 60, 280, 1240))
add("line:header", box(1456, 175, 1980, 178))
add("line:setup", box(1456, 236, 1980, 239))
add("border:chat-top", box(1475, 75, 1960, 78))
add("border:chat-bottom", box(1475, 1228, 1960, 1231))
add("border:chat-left", box(1455, 95, 1458, 1210))
add("border:chat-right", box(1977, 95, 1980, 1210))
add("border:composer-top", box(1490, 1122, 1945, 1125))
add("border:composer-bottom", box(1490, 1183, 1945, 1186))
add("border:composer-left", box(1471, 1140, 1474, 1170))
add("border:composer-right", box(1961, 1140, 1964, 1170))

categories = {}


def add_cat(cat, n, mx):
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
    add_cat(cat, n, mx)
    add_cat(name, n, mx)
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
print(
    "\n差异强度："
    + "，".join(f"{k} {v}（{v/len(vals)*100:.1f}%）" for k, v in buckets)
)
print(f"最大通道差 {int(vals.max()) if len(vals) else 0}；差异像素 {len(vals)}")

print("\n明细（差异 > 0）：")
for name in REGIONS:
    n, _k, mx = categories[name]
    if n:
        print(f"  {name:24s} {n:5d}  max={mx}")
