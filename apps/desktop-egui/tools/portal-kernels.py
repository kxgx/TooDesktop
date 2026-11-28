"""可分离核重采样（面积/三角/Catmull-Rom/Lanczos3），拟合门户海报图的 Chromium 采样。

目标：768x512 webp → object-fit:cover 186.25x111.75 设备像素（+ 底部 CSS 渐变遮罩），
与参考图逐像素对比，挑选核与亚像素偏移；Rust 侧用同一预缩放位图 1:1 绘制。
"""
import importlib.util
from pathlib import Path

import numpy as np
from PIL import Image

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location('fit', HERE / 'fit-portal-image.py')
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)

REF = np.asarray(Image.open(m.REF).convert('RGB'))
SW, SH = 768, 512


def kernel_taps(kind, x, scale):
    """返回 (支持区间整数下标, 权重)。下采样时核按 1/scale 展宽。"""
    if kind == 'box':
        r = 0.5 / scale
        i0, i1 = int(np.floor(x - r)), int(np.ceil(x + r))
        idx = np.arange(i0, i1 + 1)
        # 面积覆盖权重（源像素区间 [i-0.5, i+0.5) 与 [x-r, x+r) 的重叠）
        lo = np.maximum(idx - 0.5, x - r)
        hi = np.minimum(idx + 0.5, x + r)
        w = np.clip(hi - lo, 0, None) * scale
        return idx, w
    support = {'bilinear': 1.0, 'bicubic': 2.0, 'lanczos': 3.0}[kind] / scale
    i0, i1 = int(np.floor(x - support)), int(np.ceil(x + support))
    idx = np.arange(i0, i1 + 1)
    t = (x - idx) * scale
    if kind == 'bilinear':
        w = np.clip(1 - np.abs(t), 0, None)
    elif kind == 'bicubic':
        a = -0.5
        w = np.where(np.abs(t) <= 1, (a + 2) * np.abs(t) ** 3 - (a + 3) * np.abs(t) ** 2 + 1,
                     np.where(np.abs(t) < 2, a * np.abs(t) ** 3 - 5 * a * np.abs(t) ** 2 + 8 * a * np.abs(t) - 4 * a, 0))
    else:
        a = 3.0
        with np.errstate(divide='ignore', invalid='ignore'):
            w = np.where(np.abs(t) < 1e-8, 1.0, np.where(np.abs(t) < a, np.sinc(t) * np.sinc(t / a), 0.0))
    s = w.sum()
    return idx, (w / s if s else w)


def resample(src, xs, ys, kind):
    wmat = np.zeros((len(xs), SW))
    for i, x in enumerate(xs):
        idx, w = kernel_taps(kind, x, 1.0)
        ok = (idx >= 0) & (idx < SW)
        wmat[i, idx[ok]] += w[ok]
    hmat = np.zeros((len(ys), SH))
    for j, y in enumerate(ys):
        idx, w = kernel_taps(kind, y, 1.0)
        ok = (idx >= 0) & (idx < SH)
        hmat[j, idx[ok]] += w[ok]
    tmp = np.tensordot(hmat, src, axes=(1, 0))
    # (out_h, SW, 3) × (out_w, SW) → (out_h, 3, out_w) → (out_h, out_w, 3)
    return np.moveaxis(np.tensordot(tmp, wmat, axes=(1, 1)), 1, 2)


def cover_coords(box, ow, oh, dx, dy):
    x, y, w, h = box
    scale = max(w / SW, h / SH)
    dw, dh = SW * scale, SH * scale
    ox, oy = (dw - w) * 0.62, (dh - h) * 0.27
    xs = (np.arange(ow) + 0.5 + dx + ox) / scale - 0.5
    ys = (np.arange(oh) + 0.5 + dy + oy) / scale - 0.5
    return xs, ys, scale


def composed(src, box, kind, dx, dy, ow=186, oh=112):
    xs, ys, _ = cover_coords(box, ow, oh, dx, dy)
    img = resample(src, xs, ys, kind)
    a = m.veil_alpha(np.arange(oh), box[3])
    out = img * (1 - a[..., None]) + m.VEIL * a[..., None]
    return np.clip(np.round(out), 0, 255).astype('uint8')


def score(name, box):
    src = m.load_src(name)
    x, y, w, h = box
    rx, ry = int(round(x)), int(round(y))  # 参考图行 1035 = 图像框顶 1034.5 的整像素行
    ref = REF[ry:ry + 112, rx:rx + 186]
    mask = np.ones((112, 186), bool)
    mask[:14, :16] = False   # 圆角
    mask[50:, :] = False     # 文字
    mask[:, :18] = False     # 左侧圆角/边框
    res = []
    for kind in ('box', 'bilinear', 'bicubic', 'lanczos'):
        for dx in np.arange(-0.75, 0.76, 0.25):
            for dy in np.arange(-0.75, 0.76, 0.25):
                cand = composed(src, box, kind, dx, dy)
                d = np.abs(cand.astype(int) - ref.astype(int)).max(axis=2)
                res.append((int(((d > 0) & mask).sum()), int(((d > 2) & mask).sum()),
                            round(float(d[mask].mean()), 2), kind, round(float(dx), 2), round(float(dy), 2)))
    res.sort()
    print('==', name, ' mask px', int(mask.sum()))
    for r in res[:8]:
        print('  diff=%5d >2=%5d mad=%5.2f %s dx=%+.2f dy=%+.2f' % r)
    return composed(src, box, res[0][3], res[0][4], res[0][5])


if __name__ == '__main__':
    for name, box in m.BOXES.items():
        img = score(name, box)
        Image.fromarray(img).save(HERE / '..' / 'out' / f'portal-{name}-best.png')
