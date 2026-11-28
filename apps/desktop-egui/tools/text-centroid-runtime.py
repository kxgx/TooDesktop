"""逐文字区域墨迹质心偏移（「设置 → 运行方式」实际渲染 - 参考图）。

覆盖率 = (像素 - 底色) / (字色 - 底色) 的 alpha 加权质心，估计实际渲染相对参考图的
亚像素偏移 (dx, dy)（设备像素）。质心对 LCD 亚像素相位不敏感，适合判断「文字原点」
（Chromium 保留分数设备像素）是否对齐。

用法：python tools/text-centroid-runtime.py [out/settings-runtime.png]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/settings-runtime.png"
REF = ROOT / "docs/pixel-ref/settings-runtime-dark.png"

A = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(np.float64)
B = np.asarray(Image.open(REF).convert("RGB")).astype(np.float64)

CANVAS = (0x1B, 0x1B, 0x1E)
SHELL = (0x14, 0x14, 0x16)
PANEL = (0x24, 0x24, 0x27)
FIELD = (0x29, 0x29, 0x2D)
WASH = (0x35, 0x25, 0x2E)
TEXT = (0xED, 0xED, 0xF0)
TEXT2 = (0xC4, 0xC4, 0xCE)
MUTED = (0xA1, 0xA1, 0xAD)
ACCENT = (0xF5, 0xA3, 0xBC)
# disabled（opacity .38）按钮的等效底色/字色 = 0.38*色 + 0.62*PANEL
DIS_WASH = (42, 36, 42)
DIS_TEXT = (112, 112, 115)
DIS_MUTED = (84, 84, 90)
DIS_ACCENT = (115, 84, 96)

# name: (x0, y0, x1, y1, bg, fg) —— 设备像素
REGIONS = {
    "wordmark": (70, 14, 162, 44, SHELL, TEXT),
    "breadcrumb": (200, 12, 242, 40, SHELL, TEXT),
    "sidebar-nav-0": (54, 84, 130, 108, SHELL, TEXT2),
    "sidebar-nav-1": (54, 126, 130, 150, SHELL, TEXT2),
    "sidebar-nav-4": (54, 294, 170, 318, SHELL, TEXT2),
    "sidebar-bottom": (54, 1130, 120, 1152, SHELL, TEXT2),
    "sidebar-bottom-active": (54, 1172, 90, 1196, WASH, ACCENT),
    "h1": (300, 100, 360, 130, CANVAS, TEXT),
    "settings-nav-0": (345, 168, 430, 194, WASH, ACCENT),
    "settings-nav-0-hint": (345, 196, 440, 222, WASH, MUTED),
    "settings-nav-3": (345, 415, 430, 440, CANVAS, TEXT),
    "settings-nav-5-hint": (345, 598, 500, 620, CANVAS, MUTED),
    "h2": (650, 95, 770, 132, CANVAS, TEXT),
    "header-p": (650, 143, 1600, 172, CANVAS, MUTED),
    "card-title": (680, 218, 765, 255, PANEL, TEXT),
    "reset": (1440, 222, 1572, 252, PANEL, TEXT2),
    "way-local": (693, 331, 740, 365, WASH, ACCENT),
    "way-local-hint": (693, 373, 1016, 400, WASH, MUTED),
    "way-online": (1147, 331, 1250, 365, PANEL, TEXT),
    "way-online-hint": (1147, 373, 1436, 400, PANEL, MUTED),
    "summary-strong": (740, 455, 915, 487, FIELD, TEXT),
    "summary-small": (740, 486, 1260, 513, FIELD, MUTED),
    "summary-button": (1438, 471, 1520, 498, PANEL, TEXT),
    "advanced": (699, 549, 1062, 583, PANEL, TEXT),
    "perm-h3": (680, 610, 810, 643, PANEL, TEXT),
    "perm-note": (680, 653, 1284, 685, PANEL, MUTED),
    "persona0-strong": (698, 714, 760, 748, PANEL, TEXT),
    "persona0-small": (698, 747, 845, 776, PANEL, MUTED),
    "persona1-strong": (998, 714, 1080, 748, DIS_WASH, DIS_ACCENT),
    "persona1-small": (998, 747, 1200, 776, DIS_WASH, DIS_MUTED),
    "persona2-strong": (1298, 714, 1350, 748, PANEL, DIS_TEXT),
    "persona2-small": (1298, 747, 1465, 776, PANEL, DIS_MUTED),
    "local-only": (680, 787, 1060, 816, PANEL, MUTED),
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
print(f"ref={REF}")
print(f"{'region':24s} {'dx':>7s} {'dy':>7s} {'mass_ratio':>10s}")
rows = []
for name, (x0, y0, x1, y1, bg, fg) in REGIONS.items():
    ca, ma = centroid(A, x0, y0, x1, y1, bg, fg)
    cb, mb = centroid(B, x0, y0, x1, y1, bg, fg)
    if ca is None or cb is None:
        print(f"{name:24s} {'-':>7s} {'-':>7s} {'-':>10s}")
        continue
    dx = ca[0] - cb[0]
    dy = ca[1] - cb[1]
    ratio = ma / mb if mb else 0.0
    rows.append((abs(dx) + abs(dy), name, dx, dy, ratio))
    print(f"{name:24s} {dx:+7.3f} {dy:+7.3f} {ratio:10.4f}")

print("\n按 |dx|+|dy| 排序（>0.15 设备像素即为原点误差）：")
for score, name, dx, dy, ratio in sorted(rows, reverse=True):
    if score > 0.15:
        print(f"  {name:24s} dx={dx:+.3f} dy={dy:+.3f} mass={ratio:.4f}")
