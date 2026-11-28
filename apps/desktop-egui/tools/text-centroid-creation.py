"""「AI 创作画布」逐文字区域墨迹质心偏移（实际渲染 - 参考图）。

覆盖率 = (像素 - 底色) / (字色 - 底色)，alpha 加权质心对 LCD 相位不敏感，用于反推
Chromium 的真实文本原点。所有文字块的 dx/dy 应 <0.15 设备像素（wordmark 的字体
实例/混排相位残差单独记录）。

用法：python tools/text-centroid-creation.py [out/creation-canvas.png]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/creation-canvas.png"
REF = ROOT / "docs/pixel-ref/creation-canvas-dark.png"

A = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(float)
B = np.asarray(Image.open(REF).convert("RGB")).astype(float)

SHELL = (20, 20, 22)
CANVAS = (25, 25, 28)
NODE = (36, 36, 39)
PANEL = (36, 36, 39)
WASH = (53, 37, 46)
TEXT = (237, 237, 240)
TEXT2 = (196, 196, 206)
MUTED = (161, 161, 173)
FAINT = (146, 146, 157)
PRIMARY = (42, 21, 32)
PINKBG = (240, 138, 168)

# name: (x0, y0, x1, y1, bg, fg) —— CSS 像素
R = {
    "wordmark": (56, 10, 132, 33, SHELL, TEXT),
    "project": (162, 10, 260, 36, SHELL, TEXT),
    "save": (402, 10, 440, 33, SHELL, MUTED),
    "nav0": (43, 60, 90, 90, SHELL, TEXT2),
    "nav1": (43, 102, 90, 132, SHELL, TEXT2),
    "nav2": (43, 144, 140, 174, SHELL, TEXT2),
    "nav3": (43, 186, 120, 216, SHELL, TEXT),
    "nav4": (43, 228, 140, 258, SHELL, TEXT2),
    "projects-heading": (17, 286, 60, 318, SHELL, FAINT),
    "project-item": (41, 324, 130, 355, WASH, TEXT),
    "bottom1": (42, 895, 120, 925, SHELL, TEXT2),
    "bottom2": (42, 928, 100, 958, SHELL, TEXT2),
    "prompt-header": (301, 155, 352, 180, CANVAS, TEXT2),
    "prompt-empty": (297, 190, 425, 222, NODE, FAINT),
    "gen-header": (591, 120, 640, 150, CANVAS, TEXT),
    "gen-empty": (675, 215, 715, 245, NODE, FAINT),
    "gen-refs": (770, 284, 815, 306, NODE, FAINT),
    "out-header": (921, 142, 975, 174, CANVAS, TEXT2),
    "out-empty": (989, 230, 1030, 260, NODE, FAINT),
    "variant": (675, 82, 700, 110, NODE, TEXT),
    "composer-title": (469, 332, 522, 360, PANEL, TEXT),
    "capability": (539, 332, 630, 360, PANEL, TEXT),
    "advanced": (890, 332, 918, 360, PANEL, TEXT2),
    "ref-label": (475, 410, 525, 438, PANEL, TEXT),
    "add1": (560, 400, 592, 425, PANEL, MUTED),
    "add2": (632, 400, 662, 425, PANEL, MUTED),
    "placeholder": (469, 452, 760, 490, PANEL, FAINT),
    "hint": (469, 540, 660, 568, PANEL, MUTED),
    "model": (491, 580, 560, 608, PANEL, TEXT),
    "aspect": (687, 580, 715, 608, PANEL, TEXT),
    "resolution": (766, 580, 800, 608, PANEL, TEXT),
    "submit": (856, 580, 910, 608, PINKBG, PRIMARY),
    "duration-label": (469, 618, 490, 644, PANEL, MUTED),
    "duration-value": (499, 618, 507, 644, PANEL, TEXT),
    "duration-sec": (506, 618, 522, 644, PANEL, TEXT),
    "min4s": (530, 618, 546, 644, PANEL, MUTED),
    "max15s": (898, 618, 918, 644, PANEL, MUTED),
    "zoom100": (1478, 925, 1493, 950, PANEL, MUTED),
    "zoompct": (1497, 925, 1510, 950, PANEL, MUTED),
}


def box(x0, y0, x1, y1):
    return (int(x0 * 1.25), int(y0 * 1.25), int(np.ceil(x1 * 1.25)), int(np.ceil(y1 * 1.25)))


def centroid(img, region, bg, fg):
    X0, Y0, X1, Y1 = region
    sub = img[Y0:Y1, X0:X1]
    bgv = np.array(bg, float)
    fgv = np.array(fg, float)
    alpha = np.clip(((sub - bgv) / (fgv - bgv)).mean(axis=2), 0.0, 1.0)
    total = alpha.sum()
    if total <= 0:
        return (0.0, 0.0, 0.0)
    yy, xx = np.mgrid[Y0:Y1, X0:X1]
    return ((alpha * xx).sum() / total, (alpha * yy).sum() / total, total)


D = np.abs(A - B).max(axis=2)
print(f"actual={ACTUAL}")
for name, (x0, y0, x1, y1, bg, fg) in R.items():
    region = box(x0, y0, x1, y1)
    ca = centroid(A, region, bg, fg)
    cb = centroid(B, region, bg, fg)
    diff = int((D[region[1]:region[3], region[0]:region[2]] > 0).sum())
    print(
        f"{name:18s} diff={diff:5d} dx={ca[0] - cb[0]:+.3f} dy={ca[1] - cb[1]:+.3f} "
        f"area={ca[2]:.1f}/{cb[2]:.1f}"
    )
