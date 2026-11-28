"""拟合衣橱入口海报图（768x512 webp → 186.25x111.75 设备像素）的采样模型。

参考图：docs/pixel-ref/wardrobe-dark.png（原生 125%）。
portal 1 图像框 CSS (1265.6, 827.6, 149, 89.4) → 设备 (1582.0, 1034.5, 186.25, 111.75)。
portal 2 图像框 CSS (1426.2, 827.6, 149, 89.4) → 设备 (1782.75, 1034.5, 186.25, 111.75)。

对候选（双线性/双三次/三角核 + 亚像素偏移 dx/dy）做最小二乘，输出残差直方图，
用于决定 Rust 侧「预缩放位图 1:1 绘制」的可行性与最优核。
"""
import json
from pathlib import Path

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parents[3]
REF = ROOT / 'docs/pixel-ref/wardrobe-dark.png'
SRC = ROOT / 'apps/desktop/renderer/src/assets/wardrobe-hub'

# 设备目标框（浮点）
BOXES = {
    'music': (1582.0, 1034.5, 186.25, 111.75),
    'game': (1782.75, 1034.5, 186.25, 111.75),
}
VEIL = np.array([36.0, 35.0, 43.0])
VEIL_A = 0xE8 / 255.0  # #24232be8


def load_src(name):
    return np.asarray(Image.open(SRC / f'{name}.webp').convert('RGB'), dtype=np.float64)


def sample(img, xs, ys, mode='bilinear'):
    """双线性/最近/双三次采样（xs, ys 为像素坐标，0.5 为像素中心）。"""
    h, w = img.shape[:2]
    if mode == 'nearest':
        xi = np.clip(np.floor(xs).astype(int), 0, w - 1)
        yi = np.clip(np.floor(ys).astype(int), 0, h - 1)
        return img[yi, xi]
    x0 = np.floor(xs - 0.5)
    y0 = np.floor(ys - 0.5)
    fx = (xs - 0.5) - x0
    fy = (ys - 0.5) - y0
    x0 = np.clip(x0.astype(int), 0, w - 1)
    x1 = np.clip(x0 + 1, 0, w - 1)
    y0 = np.clip(y0.astype(int), 0, h - 1)
    y1 = np.clip(y0 + 1, 0, h - 1)
    top = img[y0, x0] * (1 - fx)[..., None] + img[y0, x1] * fx[..., None]
    bot = img[y1, x0] * (1 - fx)[..., None] + img[y1, x1] * fx[..., None]
    return top * (1 - fy)[..., None] + bot * fy[..., None]


def veil_alpha(rows, height_dev):
    """linear-gradient(0deg, veil, transparent 95%)：rows 为相对图像框顶部的行号。"""
    y = (rows + 0.5)
    d = height_dev - y
    t = d / height_dev
    a = VEIL_A * np.clip(1.0 - t / 0.95, 0.0, 1.0)
    return a[:, None]


def build(src, box, dx, dy, out_w, out_h, mode):
    x, y, w, h = box
    sw, sh = src.shape[1], src.shape[0]
    scale = max(w / sw, h / sh)
    disp_w, disp_h = sw * scale, sh * scale
    off_x = (disp_w - w) * 0.62
    off_y = (disp_h - h) * 0.27
    xs = (np.arange(out_w) + dx + off_x) / scale
    ys = (np.arange(out_h) + dy + off_y) / scale
    grid = sample(src, xs[None, :], ys[:, None], mode)
    a = veil_alpha(np.arange(out_h), h)
    return grid * (1 - a[..., None]) + VEIL * a[..., None]


def compare(name, box):
    ref = np.asarray(Image.open(REF).convert('RGB'), dtype=np.float64)
    src = load_src(name)
    x, y, w, h = box
    # 参考区域：向外多取 2px，允许 ±1 像素对位
    rx, ry = int(np.floor(x)) - 2, int(np.floor(y)) - 2
    rw, rh = int(np.ceil(w)) + 4, int(np.ceil(h)) + 4
    region = ref[ry:ry + rh, rx:rx + rw]
    best = []
    for mode in ('bilinear', 'nearest'):
        for dx in np.arange(-0.5, 0.51, 0.25):
            for dy in np.arange(-0.5, 0.51, 0.25):
                cand = build(src, box, dx, dy, rw - 4, rh - 4, mode)
                # 候选贴在参考区域里，尝试 5x5 整数对位
                for oy in range(0, 5):
                    for ox in range(0, 5):
                        if oy + cand.shape[0] > region.shape[0] or ox + cand.shape[1] > region.shape[1]:
                            continue
                        sub = region[oy:oy + cand.shape[0], ox:ox + cand.shape[1]]
                        d = np.abs(cand - sub).max(axis=2)
                        cnt = int((d > 0).sum())
                        mx = float(d.max())
                        sad = float(np.abs(cand - sub).mean())
                        best.append((cnt, mx, sad, mode, float(dx), float(dy), ox, oy))
    best.sort()
    print(f'== {name} ==')
    for row in best[:8]:
        print('  diff=%6d max=%5.1f sad=%6.3f mode=%s dx=%+.2f dy=%+.2f ox=%d oy=%d' % row)
    return best[0]


if __name__ == '__main__':
    out = {}
    for name, box in BOXES.items():
        out[name] = compare(name, box)
