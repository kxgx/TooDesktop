"""生成「石头剪刀布」屏复刻所需的两个派生资源（都由原版素材确定性地生成）。

1. `assets/rps/{rock,scissors,paper}.png`：原版 `assets/rps/*-v1.png`（1254²）在
   控件窗里以 39×39 CSS（125% → 48.75 设备像素、object-fit:contain 居中）显示。
   Chromium 对 1254→48.75 的缩小是「mipmap（box 生成）+ 三线性」族：对参考图
   `docs/pixel-ref/rps-dark.png` 拟合后 **LOD=4.5（box 1/16 与 1/32 各半）** 最接近
   （SAD 1.34–2.18 级，见下方输出与报告）。这里离线按该模型缩到 **49×49 设备像素**，
   并直接合成到控件窗玻璃底色 (109,100,107) 上输出不透明 RGB —— Rust 侧 1:1 绘制，
   避免再由 Skia 采样一次（`docs/skia-screen-migration-guide.md` 坑 13 的同族做法）。

2. `assets/fonts/TooDesktopSans-700-digits.woff2`：`.rps-score b` 的
   `font-size:23px;font-weight:700`（变量字体插值实例）只用于两位比分数字；
   现有 `fonts.rs` 的 400/500/550/600/650 档没有 700，且 650 与原版实测差
   advance 16.97 vs 17.5 设备像素（整块偏移）。这里从原版变量字体生成
   **只含 0-9 的 700 实例子集**，由 `src/rps.rs` 本地加载，不改共享的 fonts.rs。

用法（在 apps/desktop-egui 下）：python tools/build-rps-assets.py
"""
from pathlib import Path

import numpy as np
from PIL import Image
from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

REPO = Path(__file__).resolve().parents[3]
ORIG = Path(r'C:\Users\26959\文档\部署测试\TooDesktop')
SRC = ORIG / 'apps/desktop/renderer/src/assets/rps'
SRC_FONT = ORIG / 'apps/desktop/renderer/src/fonts/TooDesktopSans.woff2'
OUT_RPS = REPO / 'apps/desktop-egui/assets/rps'
OUT_FONTS = REPO / 'apps/desktop-egui/assets/fonts'
REF = REPO / 'docs/pixel-ref/rps-dark.png'

GLASS = np.array([109.0, 100.0, 107.0])
# 每张手势图在参考图里的设备像素窗口：列固定 62..111，行起点 = int(内容框顶)
#   rock   img 框页面 CSS y=445.2 → 设备 556.5，contain 居中 +2 CSS → 559.0
#   scissors y=511.0 → 638.75 +2.5 → 641.25
#   paper    y=576.8 → 721.0  +2.5 → 723.5
BOXES = {'rock': 559, 'scissors': 641, 'paper': 723}
# 拟合得到的亚像素偏移（目的像素中心相对整数网格）
DY = {'rock': 0.0, 'scissors': 0.0, 'paper': -0.5}
SIZE = 49
LOD = 4.5


def premul(src: np.ndarray) -> np.ndarray:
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


def bake_hands():
    OUT_RPS.mkdir(parents=True, exist_ok=True)
    ref = np.asarray(Image.open(REF).convert('RGB')).astype(int) if REF.exists() else None
    for name, top in BOXES.items():
        src = np.asarray(Image.open(SRC / f'{name}-v1.png').convert('RGBA'), dtype=np.float64)
        levels = [premul(src)]
        for _ in range(int(np.ceil(LOD)) + 1):
            levels.append(box_down(levels[-1]))
        xs = np.array([(i + 0.5) / SIZE * 1254.0 for i in range(SIZE)])
        ys = np.array([(j + 0.5 + DY[name]) / SIZE * 1254.0 for j in range(SIZE)])
        l0 = int(np.floor(LOD))
        t = LOD - l0
        s0 = sample_bilinear(levels[l0], xs / 2 ** l0, ys / 2 ** l0)
        s1 = sample_bilinear(levels[l0 + 1], xs / 2 ** (l0 + 1), ys / 2 ** (l0 + 1))
        pm = s0 * (1 - t) + s1 * t
        rgb = np.clip(np.round(pm[:, :, :3] + GLASS[None, None, :] * (1 - pm[:, :, 3:4])), 0, 255).astype(np.uint8)
        out = OUT_RPS / f'{name}.png'
        Image.fromarray(rgb, 'RGB').save(out)
        msg = f'{out.relative_to(REPO)}: {SIZE}x{SIZE}'
        if ref is not None:
            sub = ref[top:top + SIZE, 62:62 + SIZE]
            d = np.abs(rgb.astype(int) - sub)
            msg += f'  vs ref diff={int((d > 0).any(axis=2).sum())} sad={d.mean():.3f} max={int(d.max())}'
        print(msg)


def bake_font():
    OUT_FONTS.mkdir(parents=True, exist_ok=True)
    font = TTFont(str(SRC_FONT))
    opts = subset.Options()
    opts.name_IDs = ['*']
    opts.layout_features = ['*']
    opts.notdef_outline = True
    opts.hinting = False
    sub = subset.Subsetter(options=opts)
    sub.populate(unicodes=[ord(c) for c in '0123456789'])
    sub.subset(font)
    instancer.instantiateVariableFont(font, {'wght': 700}, inplace=True, updateFontNames=False)
    # 存 ttf（不压 woff2）：`woff2-patched` 对 fontTools 子集+实例化产物的流式解码
    # 实测报 "Invalid Woff2 File Stream truncated"；子集只有 0-9，ttf 也就十几 KB。
    font.flavor = None
    out = OUT_FONTS / 'TooDesktopSans-700-digits.ttf'
    font.save(str(out))
    print(f'{out.relative_to(REPO)}: {out.stat().st_size} bytes (wght=700, 0-9)')


if __name__ == '__main__':
    bake_hands()
    bake_font()
