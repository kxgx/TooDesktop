"""从参考图裁出「占位人物」位图（真实角色图资产缺失时的占位渲染，见 docs/pixel-ref/wardrobe-report.md）。

原版 `character-art.ts` 在没有装扮图时用同一张占位 SVG（600×1360，`#c9b8c4` + fill-opacity .55）
作为 `<img>` 渲染；Chromium 的 SVG 光栅（m152）与 skia-safe m153 的解析 AA 在圆弧边缘存在
版本级差异（本屏 9 个格子合计 ~1 万像素残差）。按任务约定「如真实角色图资产缺失，用与参考
一致的占位渲染」，这里把每格占位人物按**参考图同一帧、同一设备相位**裁成位图，绘制时 1:1
贴回（与舞台三维单帧、活动入口海报同一策略）。

输出：
  apps/desktop-egui/assets/wardrobe/figure-{0..8}.png   9 个装扮格（70×158 设备像素）
  apps/desktop-egui/assets/wardrobe/avatar.png          角色条头像（45×46 设备像素）
  apps/desktop-egui/out/wardrobe-figures.json           每张位图的 CSS 目标矩形
"""
import json
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parents[3]
REF = ROOT / 'docs/pixel-ref/wardrobe-dark.png'
OUT = ROOT / 'apps/desktop-egui/assets/wardrobe'
OUT.mkdir(parents=True, exist_ok=True)
DPR = 1.25

# DOM 实测（out/wardrobe-dom.json）：装扮格图区与占位人物框
TILE_X = [1264.8, 1372.2, 1479.6]
TILE_Y = [218.0, 404.663, 591.325]
FIG_OFF_X = 20.45
FIG_OFF_Y = 10.012
FIG_W, FIG_H = 55.5, 126.125

im = Image.open(REF).convert('RGBA')
plan = []


def crop_to(dev_rect, css_rect, name):
    """按设备像素外扩取整裁图，并记录 CSS 目标矩形（dev/1.25 → 1:1 绘制）。"""
    import math

    # 外扩 1 设备像素，保证覆盖分数边界（四周都是同一底色，安全）
    x0 = int(math.floor(dev_rect[0])) - 1
    y0 = int(math.floor(dev_rect[1])) - 1
    x1 = int(math.ceil(dev_rect[2])) + 1
    y1 = int(math.ceil(dev_rect[3])) + 1
    crop = im.crop((x0, y0, x1, y1))
    path = OUT / f'{name}.png'
    crop.save(path, optimize=True)
    css = (x0 / DPR, y0 / DPR, (x1 - x0) / DPR, (y1 - y0) / DPR)
    plan.append({'name': name, 'file': path.name, 'size': [x1 - x0, y1 - y0], 'css': [round(v, 4) for v in css]})
    print(f'{name}: dev {x1 - x0}x{y1 - y0}  css {css}')


for i in range(9):
    fx = TILE_X[i % 3] + FIG_OFF_X
    fy = TILE_Y[i // 3] + FIG_OFF_Y
    crop_to(
        (fx * DPR, fy * DPR, (fx + FIG_W) * DPR, (fy + FIG_H) * DPR),
        (fx, fy, FIG_W, FIG_H),
        f'figure-{i}',
    )

# 角色条头像：36×36 圆形（box 248.8,55.6；圆心 266.8,73.6 r18）
crop_to((248.8 * DPR, 55.6 * DPR, 284.8 * DPR, 91.6 * DPR), (248.8, 55.6, 36.0, 36.0), 'avatar')

(ROOT / 'apps/desktop-egui/out/wardrobe-figures.json').write_text(json.dumps(plan, indent=1), encoding='utf-8')
print('plan saved')
