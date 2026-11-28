"""「桌面悬浮球」逐区域亚像素位移扫描（迁移后整屏 vs 参考图）。

对每个关注区域在 ±2 设备像素内以 0.25 步长搜索最佳 (dx, dy)，输出
base（不位移差异）/ best（最佳位移差异）/ shift。所有元素最优位移应为 (0,0)；
出现整块位移就是迁移 bug（不是 AA 残差）。

用法：python tools/shift-scan-floating-ball.py [out/floating-ball.png]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image
from scipy import ndimage

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/floating-ball.png"
REF = ROOT / "docs/pixel-ref/floating-ball-dark.png"

A = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(np.float64)
B = np.asarray(Image.open(REF).convert("RGB")).astype(np.float64)

OX, OY = 1470, 535


def box(lx, ly, lw, lh, mx=4, my=4):
    return (int(OX + lx * 1.25) - mx, int(OY + ly * 1.25) - my, int(OX + (lx + lw) * 1.25) + mx, int(OY + (ly + lh) * 1.25) + my)


REGIONS = {
    "tab-bar": (1472, 537, 1968, 596),
    "tab-pressed-bg": box(216.2, 8.4, 42, 28),
    "title": box(12.8, 13.4, 36, 18),
    "tabs-text": box(220.0, 10.0, 170.0, 24.0),
    "clear-history": box(340.2, 54.8, 40, 15),
    "welcome-icon": box(187.5, 134.7, 25, 25),
    "welcome-title": box(132.5, 172.7, 135, 22.5),
    "welcome-sub": box(106.5, 208.2, 187, 18.7),
    "composer-line": box(0.8, 304.2, 398.4, 0.8),
    "phase": box(12.8, 314, 120, 15),
    "textarea": box(12.8, 336, 334.4, 51.6),
    "placeholder": box(21.6, 343.8, 150, 18),
    "send-button": box(355.2, 355.6, 32, 32),
    "voice-icon-text": box(18.8, 399.85, 63, 16.5),
    "voice-hint": box(299.2, 401.1, 88, 13.5),
    "tools-bar": (1472, 1070, 1968, 1132),
    "open-app": box(16.6, 446.15, 85.575, 16.5),
    "hide-ball": box(328.4, 446.15, 55, 16.5),
    "orb": (1895, 1145, 1975, 1225),
}

shifts = np.arange(-2.0, 2.01, 0.25)
print(f"{'region':20s} {'base':>6s} {'best':>6s} {'dx':>6s} {'dy':>6s}")
worst = 0.0
for name, (x0, y0, x1, y1) in REGIONS.items():
    a = A[y0:y1, x0:x1]
    b = B[y0:y1, x0:x1]
    base = int((np.abs(a - b).max(axis=2) > 0).sum())
    best = base
    best_shift = (0.0, 0.0)
    for dy in shifts:
        for dx in shifts:
            if dx == 0 and dy == 0:
                continue
            moved = np.stack([ndimage.shift(a[:, :, c], (dy, dx), order=1, mode="nearest") for c in range(3)], axis=2)
            n = int((np.abs(moved - b).max(axis=2) > 0).sum())
            if n < best:
                best = n
                best_shift = (float(dx), float(dy))
    worst = max(worst, abs(best_shift[0]), abs(best_shift[1]))
    flag = "" if best_shift == (0.0, 0.0) else "  ← 位移"
    print(f"{name:20s} {base:6d} {best:6d} {best_shift[0]:6.2f} {best_shift[1]:6.2f}{flag}")

print(f"\n最大最优位移分量：{worst:.2f} 设备像素" + ("（全部 (0,0)，无结构位移）" if worst == 0 else "（存在位移，需检查）"))
