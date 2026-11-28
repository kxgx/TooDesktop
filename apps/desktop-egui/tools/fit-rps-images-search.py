"""手势图采样模型搜索：几何（尺寸/亚像素偏移）+ mipmap LOD 的组合，找最小 SAD。"""
from pathlib import Path

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parents[3]
REF = ROOT / 'docs/pixel-ref/rps-dark.png'
SRC = Path(r'C:\Users\26959\文档\部署测试\TooDesktop\apps\desktop\renderer\src\assets\rps')
GLASS = np.array([109.0, 100.0, 107.0])
BOXES = {'rock': 559.0, 'scissors': 641.25, 'paper': 723.5}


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


def main():
    ref = np.asarray(Image.open(REF).convert('RGB'), dtype=np.float64)
    for name, by0 in BOXES.items():
        src = np.asarray(Image.open(SRC / f'{name}-v1.png').convert('RGBA'), dtype=np.float64)
        imgs = [premul(src)]
        for _ in range(6):
            imgs.append(box_down(imgs[-1]))
        ow = oh = 49
        pad = 4
        region = ref[int(by0) - pad:int(by0) + oh + pad, 62 - pad:62 + ow + pad]
        ref_sub = region[pad:pad + oh, pad:pad + ow]
        best = None
        for size in (48.75, 49.0):
            for dx in (-0.5, -0.25, 0.0, 0.25, 0.5):
                for dy in (-0.5, -0.25, 0.0, 0.25, 0.5):
                    xs = np.array([(i + 0.5 + dx) / size * 1254.0 for i in range(ow)])
                    ys = np.array([(j + 0.5 + dy) / size * 1254.0 for j in range(oh)])
                    for lod in (4.0, 4.5, 4.685, 5.0):
                        l0 = int(np.floor(lod))
                        t = lod - l0
                        s0 = sample_bilinear(imgs[l0], xs / 2 ** l0, ys / 2 ** l0)
                        s1 = sample_bilinear(imgs[l0 + 1], xs / 2 ** (l0 + 1), ys / 2 ** (l0 + 1))
                        cand = compose(s0 * (1 - t) + s1 * t)
                        d = np.abs(cand - ref_sub)
                        sad = float(d.mean())
                        if best is None or sad < best[0]:
                            best = (sad, int((d > 0).any(axis=2).sum()), float(d.max()), size, dx, dy, lod)
        print(f'{name}: sad={best[0]:.3f} diff={best[1]} max={best[2]:.1f} size={best[3]:.2f} dx={best[4]:+.2f} dy={best[5]:+.2f} lod={best[6]:.3f}')
        # 同时给出「标准几何（48.75，无偏移）+ 最优 lod」的数字
        xs = np.array([(i + 0.5) / 48.75 * 1254.0 for i in range(ow)])
        ys = np.array([(j + 0.5) / 48.75 * 1254.0 for j in range(oh)])
        for lod in (4.0, 4.5, 4.685, 5.0):
            l0 = int(np.floor(lod)); t = lod - l0
            s0 = sample_bilinear(imgs[l0], xs / 2 ** l0, ys / 2 ** l0)
            s1 = sample_bilinear(imgs[l0 + 1], xs / 2 ** (l0 + 1), ys / 2 ** (l0 + 1))
            d = np.abs(compose(s0 * (1 - t) + s1 * t) - ref_sub)
            print(f'   std lod={lod:.3f}: sad={d.mean():.3f} diff={int((d > 0).any(axis=2).sum())} max={d.max():.1f}')


if __name__ == '__main__':
    main()
