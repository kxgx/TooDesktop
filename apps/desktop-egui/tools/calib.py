"""基线标定：对每个文本块在 ±3 物理像素内平移 egui 截图，求差异最小的 (dx,dy)。"""
from pathlib import Path
from PIL import Image, ImageChops

REPO = Path(r"C:\Users\26959\文档\部署测试\TooDesktop-Rust")
A = Image.open(REPO / "docs/pixel-ref/settings-models-dark.png").convert("L")
B = Image.open(REPO / "apps/desktop-egui/out/settings-models.png").convert("L")

REGIONS = {
    "wordmark": (56, 8, 132, 36),
    "breadcrumb": (163, 8, 196, 36),
    "sidebar-nav": (18, 55, 200, 268),
    "sidebar-bottom": (18, 890, 215, 970),
    "nav-h1": (246, 68, 320, 108),
    "nav-strongs": (278, 130, 460, 510),
    "h2-模型": (522, 74, 620, 112),
    "header-p": (522, 112, 1286, 158),
    "ready-strong": (545, 193, 700, 220),
    "hw-line": (545, 222, 1100, 250),
    "btn-open": (1034, 203, 1162, 239),
    "btn-recheck": (1170, 203, 1262, 239),
    "dl-strong": (592, 286, 800, 313),
    "dl-small": (592, 312, 1150, 355),
    "dl-button": (1160, 308, 1246, 336),
    "manual": (545, 380, 900, 412),
    "dir": (545, 430, 800, 455),
    "more": (545, 505, 1010, 536),
    "icons-appbar": (1355, 8, 1452, 40),
    "icons-sidebar": (15, 55, 45, 268),
    "icons-nav": (248, 130, 275, 510),
    "logo": (28, 8, 55, 38),
}

def score(box, dx, dy):
    x0, y0, x1, y1 = [int(round(v * 1.25)) for v in box]
    ca = A.crop((x0, y0, x1, y1))
    cb = B.crop((x0 - dx, y0 - dy, x1 - dx, y1 - dy))
    h = ImageChops.difference(ca, cb).histogram()
    return sum(h[i] * min(i, 30) for i in range(256))  # 加权差异

print(f"{'region':<14} {'best(dx,dy)':<12} {'score':>10}  {'score@0,0':>10}  改善")
for name, box in REGIONS.items():
    best = None
    for dy in range(-3, 4):
        for dx in range(-3, 4):
            s = score(box, dx, dy)
            if best is None or s < best[0]:
                best = (s, dx, dy)
    s0 = score(box, 0, 0)
    print(f"{name:<14} ({best[1]:+d},{best[2]:+d})       {best[0]:10d}  {s0:10d}  {(1 - best[0] / max(s0, 1)) * 100:5.1f}%")
