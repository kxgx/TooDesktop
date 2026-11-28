"""确定 Chromium（125%）把 1254² 手势 PNG 缩到 39×39 CSS（48.75 设备像素）时的采样模型。

参考图 docs/pixel-ref/rps-dark.png（Chromium 152，原生 125%）。
`img` 盒子 CSS 39×43、object-fit:contain → 内容 39×39 居中：
  第 1 张页面 CSS (49.6, 447.2)→设备 (62.0, 559.0)；第 2 张 y=511→(62, 638.75)；
  第 3 张 y=576.8→(62, 721.0)。设备尺寸 48.75×48.75（分数）。

对候选核（双线性 / box-mipmap 各级 + 三线性 / 面积平均 / PIL 各种滤波器）做逐像素
比较（合成到底色 109,100,107），输出差异数与最大通道差。
"""
from pathlib import Path

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parents[3]
REF = ROOT / 'docs/pixel-ref/rps-dark.png'
SRC = Path(r'C:\Users\26959\文档\部署测试\TooDesktop\apps\desktop\renderer\src\assets\rps')

# 设备目标框（浮点；x=62 恒等）
BOXES = {
    'rock': (62.0, 559.0),
    'scissors': (62.0, 641.25),
    'paper': (62.0, 723.5),
}
SIZE = 48.75
GLASS = np.array([109.0, 100.0, 107.0])


def premul(src):
    a = src[:, :, 3:4] / 255.0
    return np.concatenate([src[:, :, :3] * a, a], axis=2)


def sample_bilinear(img, xs, ys):
    h, w = img.shape[:2]
    gx = np.broadcast_to(xs[None, :], (ys.size, xs.size))
    gy = np.broadcast_to(ys[:, None], (ys.size, xs.size))
    x0 = np.floor(gx - 0.5)
    y0 = np.floor(gy - 0.5)
    fx = ((gx - 0.5) - x0)[..., None]
    fy = ((gy - 0.5) - y0)[..., None]
    x0c = np.clip(x0.astype(int), 0, w - 1)
    x1c = np.clip(x0c + 1, 0, w - 1)
    y0c = np.clip(y0.astype(int), 0, h - 1)
    y1c = np.clip(y0c + 1, 0, h - 1)
    top = img[y0c, x0c] * (1 - fx) + img[y0c, x1c] * fx
    bot = img[y1c, x0c] * (1 - fx) + img[y1c, x1c] * fx
    return top * (1 - fy) + bot * fy


def box_down(img):
    h, w = img.shape[:2]
    h2, w2 = h // 2, w // 2
    return img[:h2 * 2, :w2 * 2].reshape(h2, 2, w2, 2, 4).mean(axis=(1, 3))


def compose(pm):
    return pm[:, :, :3] + GLASS[None, None, :] * (1 - pm[:, :, 3:4])


def diff_stats(cand, ref):
    d = np.abs(cand - ref)
    return int((d > 0).any(axis=2).sum()), float(d.max()), float(d.mean())


def region_for(ox, oy, ow, oh, pad=2):
    ref = np.asarray(Image.open(REF).convert('RGB'), dtype=np.float64)
    x0, y0 = int(np.floor(ox)) - pad, int(np.floor(oy)) - pad
    return ref[y0:y0 + oh + 2 * pad, x0:x0 + ow + 2 * pad]


def fit(name, src, models):
    bx, by = BOXES[name]
    ow = oh = int(np.ceil(SIZE))
    region = region_for(bx, by, ow, oh)
    ref_sub = region[2:2 + oh, 2:2 + ow]
    print(f'== {name} ==')
    for label, model in models:
        cand = model(src, bx, by, ow, oh)
        cnt, mx, sad = diff_stats(cand, ref_sub)
        print(f'  {label:34s} diff={cnt:5d} max={mx:5.1f} sad={sad:6.3f}')


def mk_geometry(bx, by, i, j, size=SIZE):
    """目标像素 (i,j) 中心对应的源坐标（源 1254²）。"""
    return (i + 0.5) / size * 1254.0, (j + 0.5) / size * 1254.0


def model_bilinear(src, bx, by, ow, oh):
    pm = premul(src)
    xs = np.array([(i + 0.5) / SIZE * 1254.0 for i in range(ow)])
    ys = np.array([(j + 0.5) / SIZE * 1254.0 for j in range(oh)])
    return compose(sample_bilinear(pm, xs, ys))


def model_mip(lod):
    def f(src, bx, by, ow, oh):
        pm = premul(src)
        l0 = int(np.floor(lod))
        t = lod - l0
        xs = np.array([(i + 0.5) / SIZE * 1254.0 for i in range(ow)])
        ys = np.array([(j + 0.5) / SIZE * 1254.0 for j in range(oh)])
        imgs = [pm]
        for _ in range(int(np.ceil(lod)) + 1):
            imgs.append(box_down(imgs[-1]))
        def s(lv):
            return sample_bilinear(imgs[lv], xs / (2 ** lv), ys / (2 ** lv))
        return compose(s(l0) * (1 - t) + s(l0 + 1) * t)
    return f


def model_pil(filt):
    def f(src, bx, by, ow, oh):
        scale = 8
        big = Image.fromarray(src.astype(np.uint8), 'RGBA').resize((ow * scale, oh * scale), filt)
        bigpm = premul(np.asarray(big, dtype=np.float64))
        xs = (np.arange(ow) + 0.5) * scale
        ys = (np.arange(oh) + 0.5) * scale
        return compose(sample_bilinear(bigpm, xs, ys))
    return f


if __name__ == '__main__':
    models = [('bilinear', model_bilinear)]
    for lod in (3.0, 4.0, 4.5, 4.685, 5.0, 5.5):
        models.append((f'mipmap lod={lod:.3f}', model_mip(lod)))
    for filt, nm in ((Image.BOX, 'box'), (Image.BILINEAR, 'bilinear'), (Image.BICUBIC, 'bicubic'), (Image.LANCZOS, 'lanczos')):
        models.append((f'pil-{nm}-8x', model_pil(filt)))
    for name in BOXES:
        src = np.asarray(Image.open(SRC / f'{name}-v1.png').convert('RGBA'), dtype=np.float64)
        fit(name, src, models)
