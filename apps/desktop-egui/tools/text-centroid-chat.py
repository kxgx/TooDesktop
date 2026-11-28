"""逐文字区域墨迹质心偏移（聊天屏 Skia 迁移：实际渲染 - 参考图）。

对每个文字区域用「覆盖率 = (像素 - 底色) / (字色 - 底色)」的 alpha 加权质心，
估计实际渲染相对参考图的亚像素偏移 (dx, dy)（设备像素）。
质心对 LCD 亚像素相位不敏感，适合反推 Chromium 的真实文本原点（分数像素）。

与 settings 版 `text-centroid.py` 同一算法；区域表按聊天屏（1600×1000 CSS @125%）重建。

用法：python tools/text-centroid-chat.py [out/chat-skia.png]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/chat-skia.png"
REF = ROOT / "docs/pixel-ref/chat-dark.png"

A = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(np.float64)
B = np.asarray(Image.open(REF).convert("RGB")).astype(np.float64)

SHELL = (0x14, 0x14, 0x16)
CANVAS = (0x1B, 0x1B, 0x1E)
PANEL = (0x24, 0x24, 0x27)
FIELD = (0x29, 0x29, 0x2D)
WASH = (0x35, 0x25, 0x2E)
CAPTION = (0x18, 0x18, 0x18)
STOPBG = (0x2A, 0x2A, 0x2A)
PINKBG = (0xF0, 0x8A, 0xA8)
TEXT = (0xED, 0xED, 0xF0)
TEXT2 = (0xC4, 0xC4, 0xCE)
MUTED = (0xA1, 0xA1, 0xAD)
FAINT = (0x92, 0x92, 0x9D)
ACCENT = (0xF5, 0xA3, 0xBC)
PRIMARY_TEXT = (0x2A, 0x15, 0x20)
STOP_TEXT = (0xBB, 0xBB, 0xBB)
PLACEHOLDER = (0x75, 0x75, 0x75)

# name: (x0, y0, x1, y1, bg, fg) —— 设备像素（CSS × 1.25），只框住字形墨迹。
REGIONS = {
    "wordmark": (70, 14, 158, 40, SHELL, TEXT),
    "breadcrumb": (203, 12, 241, 40, SHELL, TEXT),
    "nav-label-0": (54, 82, 120, 108, SHELL, TEXT2),
    "nav-label-1": (54, 134, 120, 160, SHELL, TEXT),
    "nav-label-2": (54, 186, 140, 216, SHELL, TEXT2),
    "nav-label-3": (54, 238, 140, 268, SHELL, TEXT2),
    "nav-label-4": (54, 292, 170, 320, SHELL, TEXT2),
    "bottom-label": (54, 1130, 120, 1156, SHELL, TEXT2),
    "bottom2-label": (54, 1172, 100, 1198, SHELL, TEXT2),
    "status": (352, 101, 432, 126, CAPTION, (0xFF, 0xFF, 0xFF)),
    "mic-label": (770, 1153, 880, 1180, PINKBG, PRIMARY_TEXT),
    "stop-label": (963, 1153, 1002, 1180, STOPBG, STOP_TEXT),
    "h2": (1475, 97, 1535, 127, PANEL, TEXT),
    "presence": (1491, 134, 1555, 159, PANEL, MUTED),
    "permission": (1789, 112, 1837, 139, PANEL, MUTED),
    "setup-text": (1472, 193, 1610, 218, WASH, TEXT),
    "setup-dl": (1704, 193, 1798, 218, WASH, ACCENT),
    "setup-cfg": (1829, 193, 1952, 218, WASH, ACCENT),
    "time-1": (1683, 268, 1753, 292, PANEL, FAINT),
    "time-2": (1683, 603, 1753, 627, PANEL, FAINT),
    "msg-a1": (1540, 324, 1770, 352, FIELD, TEXT),
    "msg-u1": (1733, 390, 1946, 418, PINKBG, PRIMARY_TEXT),
    "msg-a2": (1540, 456, 1665, 484, FIELD, TEXT),
    "msg-a3-0": (1540, 513, 1875, 541, FIELD, TEXT),
    "msg-a3-1": (1540, 543, 1596, 570, FIELD, TEXT),
    "msg-u2": (1628, 659, 1946, 687, PINKBG, PRIMARY_TEXT),
    "msg-a4-0": (1540, 725, 1875, 753, FIELD, TEXT),
    "msg-a4-1": (1540, 754, 1805, 782, FIELD, TEXT),
    "placeholder": (1487, 1139, 1670, 1167, CANVAS, PLACEHOLDER),
    "composer-small": (1476, 1192, 1693, 1215, PANEL, FAINT),
}


def centroid(img, x0, y0, x1, y1, bg, fg):
    sub = img[y0:y1, x0:x1]
    bg = np.array(bg, float)
    fg = np.array(fg, float)
    a = ((sub - bg) / (fg - bg)).mean(axis=2)
    a = np.clip(a, 0.0, 1.0)
    total = a.sum()
    if total <= 0:
        return None, 0.0
    ys, xs = np.mgrid[y0:y1, x0:x1]
    return ((a * xs).sum() / total, (a * ys).sum() / total), total


print(f"actual={ACTUAL}")
print(f"{'region':16s} {'dx':>7s} {'dy':>7s} {'mass_ratio':>10s}")
rows = []
for name, (x0, y0, x1, y1, bg, fg) in REGIONS.items():
    ca, ma = centroid(A, x0, y0, x1, y1, bg, fg)
    cb, mb = centroid(B, x0, y0, x1, y1, bg, fg)
    if ca is None or cb is None:
        print(f"{name:16s} {'-':>7s} {'-':>7s} {'-':>10s}")
        continue
    dx = ca[0] - cb[0]
    dy = ca[1] - cb[1]
    ratio = ma / mb if mb else 0.0
    rows.append((abs(dx) + abs(dy), name, dx, dy, ratio))
    print(f"{name:16s} {dx:+7.3f} {dy:+7.3f} {ratio:10.4f}")

print("\n按 |dx|+|dy| 排序（>0.15 设备像素即为原点误差）：")
for score, name, dx, dy, ratio in sorted(rows, reverse=True):
    if score > 0.15:
        print(f"  {name:16s} dx={dx:+.3f} dy={dy:+.3f}")
