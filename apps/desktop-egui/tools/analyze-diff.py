"""对比参考图与 egui 截图：差异网格定位 + 关键区域并排裁剪。"""
from pathlib import Path
import sys
from PIL import Image, ImageChops

REPO = Path(r"C:\Users\26959\文档\部署测试\TooDesktop-Rust")
A = REPO / "docs/pixel-ref/settings-models-dark.png"
B = REPO / "apps/desktop-egui/out/settings-models.png"

a = Image.open(A).convert("RGB")
b = Image.open(B).convert("RGB")
assert a.size == b.size, (a.size, b.size)

diff = ImageChops.difference(a, b).convert("L")
W, H = a.size
px = diff.load()

# 网格统计（50 物理像素一格）
CELL = 50
grid = {}
for gy in range(H // CELL):
    for gx in range(W // CELL):
        n = 0
        for y in range(gy * CELL, (gy + 1) * CELL):
            for x in range(gx * CELL, (gx + 1) * CELL):
                if px[x, y] > 2:
                    n += 1
        if n:
            grid[(gx, gy)] = n

top = sorted(grid.items(), key=lambda kv: -kv[1])[:40]
print("== 差异热点网格（格坐标=物理px/50，计数）==")
for (gx, gy), n in top:
    print(f"  cell({gx:3d},{gy:3d}) css({gx*40:4d}-{gx*40+40:4d},{gy*40:4d}-{gy*40+40:4d})  diff={n}")

total = sum(grid.values())
print(f"总差异像素(>2): {total}  网格数: {len(grid)}")

# 并排裁剪
def crop(img, box):
    return img.crop([int(v * 1.25) for v in box])

def side_by_side(name, box):
    ca, cb = crop(a, box), crop(b, box)
    w, h = ca.size
    out = Image.new("RGB", (w, h * 2 + 8), (255, 0, 255))
    out.paste(ca, (0, 0))
    out.paste(cb, (0, h + 8))
    out.save(REPO / f"apps/desktop-egui/out/cmp-{name}.png")
    print(f"cmp-{name}.png  css box={box}")

side_by_side("header-p", (520, 70, 1290, 160))
side_by_side("head", (540, 190, 1270, 270))
side_by_side("download", (540, 270, 1270, 372))
side_by_side("wordmark", (0, 0, 320, 44))
side_by_side("nav", (230, 300, 480, 400))
side_by_side("manual-dir", (540, 375, 1000, 460))
side_by_side("more", (515, 485, 1010, 560))
side_by_side("sidebar", (0, 50, 230, 320))
