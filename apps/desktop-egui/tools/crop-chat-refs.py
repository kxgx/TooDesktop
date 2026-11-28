"""裁剪参考图关键区域放大（3x）供目视核对。"""
from pathlib import Path
from PIL import Image

REPO = Path(r"C:\Users\26959\文档\部署测试\TooDesktop-Rust")
A = Image.open(REPO / "docs/pixel-ref/chat-dark.png").convert("RGB")
out = REPO / "apps/desktop-egui/out"

def crop(name, x0, y0, x1, y1, scale=3):
    """css 坐标裁剪放大"""
    box = tuple(int(round(v * 1.25)) for v in (x0, y0, x1, y1))
    img = A.crop(box)
    img = img.resize((img.width * scale, img.height * scale), Image.NEAREST)
    img.save(out / f"zoom-{name}.png")
    print(name, img.size)

crop("avatar", 1174, 255, 1220, 300, 6)
crop("header-right", 1395, 78, 1590, 122)
crop("status-dock", 240, 60, 880, 130, 2)
crop("dock-buttons", 550, 895, 840, 975, 3)
crop("composer", 1164, 885, 1590, 990, 2)
crop("sidebar-active", 0, 50, 230, 150, 3)
crop("setup-bar", 1164, 135, 1590, 200, 2)
crop("bubble-a3", 1210, 395, 1580, 475, 2)
crop("time2", 1300, 478, 1460, 505, 4)
