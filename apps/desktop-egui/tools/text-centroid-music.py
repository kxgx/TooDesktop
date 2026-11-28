"""「音乐模式」屏逐文字/图标区域墨迹质心偏移（实际渲染 - 参考图）。

覆盖率 = clamp(((像素 − 底色)·(字色 − 底色)) / |字色 − 底色|², 0, 1) 的通道均值，
按覆盖率加权求质心。质心对 LCD 亚像素相位不敏感，适合反推亚像素位移。

用法（apps/desktop-egui 下）：
    python tools/text-centroid-music.py out/music-mode.png [out/music-mode-centroid.txt]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/music-mode.png"
REF = ROOT / "docs/pixel-ref/music-mode-dark.png"
OUT = Path(sys.argv[2]) if len(sys.argv) > 2 else APP / "out/music-mode-centroid.txt"

A = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(np.float64)
B = np.asarray(Image.open(REF).convert("RGB")).astype(np.float64)

PANEL = (0x24, 0x24, 0x27)
TEXT = (0xED, 0xED, 0xF0)
TEXT2 = (0xC4, 0xC4, 0xCE)
MUTED = (0xA1, 0xA1, 0xAD)
PINK = (0xE8, 0x71, 0x91)
ACCENT_INK = (0x26, 0x16, 0x1E)
# 0.38 层合成后的主按钮底/字（draw_disabled_primary 的 save_layer_alpha(97)）
BTN_BG = (0x71, 0x4A, 0x58)
BTN_FG = (0x26, 0x1E, 0x24)

# name: (x0, y0, x1, y1, bg, fg)
REGIONS = {
    "text:eyebrow": (704, 442, 800, 466, PANEL, MUTED),
    "text:dialog-h2": (704, 466, 800, 496, PANEL, TEXT),
    "text:controls-title": (748, 532, 850, 570, PANEL, TEXT),
    "text:controls-subtitle": (748, 574, 952, 602, PANEL, MUTED),
    "text:enter": (742, 632, 850, 657, BTN_BG, BTN_FG),
    "text:manage": (905, 632, 990, 657, PANEL, TEXT2),
    "text:note": (700, 680, 1022, 706, PANEL, MUTED),
    "text:preference-label": (700, 748, 840, 780, PANEL, TEXT),
    "text:preference-small": (700, 780, 1038, 806, PANEL, MUTED),
    "text:check-mark": (1281, 772, 1294, 785, PINK, ACCENT_INK),
    "icon:disc3": (700, 552, 738, 590, PANEL, PINK),
    "icon:close-x": (1258, 454, 1286, 481, PANEL, TEXT),
    "icon:play": (714, 632, 740, 658, BTN_BG, BTN_FG),
    "icon:settings2": (878, 632, 906, 660, PANEL, TEXT2),
}


def alpha(patch, bg, fg):
    bg = np.array(bg, float)
    fg = np.array(fg, float)
    v = fg - bg
    a = ((patch - bg) @ v) / float(v @ v)
    return np.clip(a, 0, 1)


def centroid(sub, x0, y0):
    ys, xs = np.mgrid[y0 : y0 + sub.shape[0], x0 : x0 + sub.shape[1]]
    tot = sub.sum()
    if tot <= 1e-6:
        return float("nan"), float("nan")
    return float((xs * sub).sum() / tot), float((ys * sub).sum() / tot)


lines = [f"actual={ACTUAL}", f"ref={REF}", f"{'region':26s} {'dx':>7s} {'dy':>7s} {'ink(A)':>8s} {'ink(B)':>8s}"]
for name, (x0, y0, x1, y1, bg, fg) in REGIONS.items():
    aa = alpha(A[y0:y1, x0:x1], bg, fg)
    bb = alpha(B[y0:y1, x0:x1], bg, fg)
    ax, ay = centroid(aa, x0, y0)
    bx, by = centroid(bb, x0, y0)
    lines.append(
        f"{name:26s} {ax - bx:+7.3f} {ay - by:+7.3f} {aa.sum():8.1f} {bb.sum():8.1f}"
    )
text = "\n".join(lines)
print(text)
OUT.write_text(text + "\n", encoding="utf-8")
print(f"\n写出 {OUT}")
