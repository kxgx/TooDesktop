"""采样参考图关键颜色（alpha 合成后的最终值）与边框行；小区域取众数抗噪。"""
from pathlib import Path
from PIL import Image
from collections import Counter

REPO = Path(r"C:\Users\26959\文档\部署测试\TooDesktop-Rust")
A = Image.open(REPO / "docs/pixel-ref/chat-dark.png").convert("RGB")
pa = A.load()

def mode_rect(x, y, w=6, h=6):
    """css 坐标小区域众数色"""
    c = Counter()
    for dy in range(h):
        for dx in range(w):
            c[pa[int(round(x * 1.25)) + dx, int(round(y * 1.25)) + dy]] += 1
    (r, g, b), n = c.most_common(1)[0]
    return f"#{r:02x}{g:02x}{b:02x}  rgb({r},{g},{b}) [{n}/{w*h}]"

pts = {
    "stage bg": (600, 500),
    "status pill bg": (276, 82),
    "dock bg": (727, 910),
    "mic btn bg": (612, 920),
    "stop btn bg": (745, 918),
    "page canvas bg": (232, 500),
    "chat panel bg": (1400, 820),
    "bubble assistant bg": (1240, 265),
    "bubble user bg": (1382, 340),
    "avatar corner (wash)": (1181, 263),
    "avatar figure": (1195, 285),
    "setup bar bg": (1300, 170),
    "composer box bg": (1300, 935),
    "send btn bg": (1546, 912),
    "send btn edge": (1535, 924),
    "sidebar bg": (120, 400),
    "nav active bg": (150, 112),
    "nav active bg2": (60, 130),
    "appbar bg": (600, 22),
    "permission pill bg": (1420, 100),
    "settings btn (icon bg)": (1519, 100),
}
for name, (x, y) in pts.items():
    print(f"{name:<26} -> {mode_rect(x, y)}")

print()
# 边框线（css 线位置 -> 物理行）；打印附近 3 行
def scan_v(name, x_css, y_css):
    x = int(round(x_css * 1.25))
    rows = []
    for y in range(int(round(y_css * 1.25)) - 2, int(round(y_css * 1.25)) + 3):
        r, g, b = pa[x, y]
        rows.append(f"y{y}:#{r:02x}{g:02x}{b:02x}")
    print(f"{name:<26} " + " ".join(rows))

def scan_h(name, y_css, x_css):
    y = int(round(y_css * 1.25))
    cols = []
    for x in range(int(round(x_css * 1.25)) - 2, int(round(x_css * 1.25)) + 3):
        r, g, b = pa[x, y]
        cols.append(f"x{x}:#{r:02x}{g:02x}{b:02x}")
    print(f"{name:<26} " + " ".join(cols))

scan_v("appbar bottom (43.2)", 800, 43.2)
scan_h("sidebar right (223.2)", 500, 223.2)
scan_v("chat panel top (60)", 1400, 60)
scan_h("chat panel left (1164)", 800, 1164)
scan_v("header bottom (141.2)", 1400, 141.2)
scan_v("setup-bar bottom (189.6)", 1300, 189.6)
scan_v("composer box top (898.1)", 1300, 898.1)
scan_h("composer box left (1176.8)", 930, 1176.8)
scan_v("status pill top (76)", 300, 76)
scan_v("dock top (904)", 600, 904)
