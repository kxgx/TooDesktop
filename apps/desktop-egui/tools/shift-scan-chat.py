"""逐区域亚像素位移扫描（聊天屏 Skia 迁移：实际渲染 vs 参考图）。

对每个关注区域，在 ±2 设备像素内以 0.25 步长搜索最佳 (dx, dy)（对实际渲染图的区域
做双线性平移），输出：base（不位移的差异像素）/ best（最佳位移后的差异像素）/ 位移。
判据用平均绝对误差（对标量位移更敏感）。

**结论要求**：全部区域最优位移 = (0,0)，即差异不能被任何纯位移解释（不是迁移 bug，
而是 AA 覆盖率差）。用法：

    python tools/shift-scan-chat.py [out/chat-skia.png]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image
from scipy import ndimage

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]

ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/chat-skia.png"
REF = ROOT / "docs/pixel-ref/chat-dark.png"

a = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(np.float64)
b = np.asarray(Image.open(REF).convert("RGB")).astype(np.float64)


def css(x0, y0, x1, y1):
    return (int(round(x0 * 1.25)), int(round(y0 * 1.25)), int(round(x1 * 1.25)), int(round(y1 * 1.25)))


REGIONS = {
    # 顶栏
    "brand-image": css(28, 9, 53, 34),
    "wordmark-text": css(54, 10, 128, 33),
    "breadcrumb": css(162, 9, 194, 33),
    "icon-help": css(1363, 12, 1382, 31),
    "icon-moon": css(1396, 13, 1414, 31),
    "icon-appbar-settings": css(1428, 13, 1446, 31),
    # 侧栏
    "nav-icon-0": css(17, 67, 37, 87),
    "nav-label-0": css(43, 66, 110, 87),
    "nav-icon-1": css(17, 109, 37, 129),
    "nav-label-1": css(43, 108, 110, 129),
    "nav-icon-4": css(17, 235, 37, 255),
    "nav-label-4": css(43, 234, 110, 255),
    "bottom-icon-1": css(17, 904, 37, 924),
    "bottom-label-1": css(43, 904, 98, 925),
    "bottom-icon-2": css(17, 937, 37, 957),
    "bottom-label-2": css(43, 937, 74, 958),
    "sidebar-warn-dot": css(196, 943, 205, 952),
    "sidebar-active": css(9, 100, 214.2, 138),
    "focus-ring": css(5.8, 96.8, 217.4, 141.2),
    # 舞台
    "status-pill": css(256, 76, 355, 106),
    "status-dot": css(266, 86, 276, 96),
    "status-text": css(281, 80, 345, 101),
    "dock": css(560.9, 904, 827.1, 964),
    "mic-button": css(568.9, 912, 724.5, 956),
    "mic-icon": css(590, 924, 610, 944),
    "mic-label": css(615, 921, 705, 945),
    "stop-button": css(734.5, 912, 819.1, 956),
    "stop-icon": css(751, 925, 769, 943),
    "stop-label": css(769, 921, 803, 945),
    # 对话面板头部
    "h2": css(1178, 77, 1228, 102),
    "name-chevron": css(1229, 81, 1249, 101),
    "presence-dot": css(1179, 113, 1189, 123),
    "presence": css(1191, 107, 1245, 128),
    "permission-pill": css(1404.6, 86.8, 1495.2, 114.8),
    "permission-icon": css(1413, 92, 1430, 110),
    "permission-text": css(1430, 90, 1470, 112),
    "permission-chevron": css(1470, 93, 1486, 109),
    "header-settings": css(1508, 90, 1530, 112),
    "header-trash": css(1547, 90, 1569, 112),
    # 配置横条
    "setup-text": css(1177, 154, 1288, 175),
    "setup-dl": css(1363, 154, 1438, 175),
    "setup-cfg": css(1462, 154, 1562, 175),
    # 消息
    "time-1": css(1346, 214, 1402, 234),
    "avatar-1": css(1177, 258, 1212, 293),
    "msg-a1": css(1231, 259, 1416, 282),
    "bubble-a1": css(1218.8, 250.9, 1428.8, 292),
    "msg-u1": css(1385, 312, 1557, 336),
    "bubble-u1": css(1373.2, 304, 1569.2, 345.1),
    "avatar-2": css(1177, 364, 1212, 399),
    "msg-a2": css(1231, 365, 1332, 388),
    "msg-a3-0": css(1231, 410, 1500, 433),
    "msg-a3-1": css(1231, 434, 1277, 457),
    "bubble-a3": css(1218.8, 402.2, 1523.3, 466.4),
    "time-2": css(1346, 482, 1402, 502),
    "msg-u2": css(1301, 527, 1557, 550),
    "avatar-3": css(1177, 602, 1212, 637),
    "msg-a4-0": css(1231, 580, 1500, 603),
    "msg-a4-1": css(1231, 603, 1445, 627),
    "bubble-a4": css(1218.8, 572, 1523.3, 636.2),
    # 合成器
    "composer-box": css(1176.8, 898.1, 1571.2, 948.7),
    "placeholder": css(1189, 910, 1336, 934),
    "composer-mic": css(1496, 914, 1516, 934),
    "send-circle": css(1528.4, 905.9, 1564.4, 941.9),
    "send-arrow": css(1536, 914, 1556, 934),
    "composer-small": css(1180, 953, 1355, 973),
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
            if s < best[0] - 1e-9:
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
