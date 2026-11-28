"""差异归因分类：把差异像素分为 文字/图标/结构 三类（供对比报告）。

文字与图标区域取自布局常量（css 坐标）；结构 = 色块/边框/圆角，必须为 0 差异。
"""
from pathlib import Path
from PIL import Image

REPO = Path(r"C:\Users\26959\文档\部署测试\TooDesktop-Rust")
A = Image.open(REPO / "docs/pixel-ref/settings-models-dark.png").convert("RGB")
B = Image.open(REPO / "apps/desktop-egui/out/settings-models.png").convert("RGB")
pa, pb = A.load(), B.load()

# 文字区域（css，含 padding 2）
TEXT = [
    (56, 8, 132, 36),      # wordmark
    (163, 8, 196, 36),     # breadcrumb
    (43, 64, 210, 90), (43, 106, 210, 132), (43, 148, 210, 174), (43, 190, 210, 216),
    (43, 232, 210, 258),   # sidebar nav labels
    (42, 900, 215, 926), (42, 933, 215, 959),  # sidebar bottom labels
    (246, 68, 320, 108),   # h1
    (278, 132, 470, 512),  # nav strongs + smalls
    (522, 74, 620, 112),   # h2
    (522, 112, 1286, 158), # header p
    (543, 192, 700, 220),  # ready
    (560, 222, 1100, 250), # hw
    (1040, 206, 1160, 238), (1176, 206, 1258, 238),  # head buttons 文本
    (588, 285, 800, 313),  # dl strong
    (588, 312, 1150, 356), # dl small
    (1180, 308, 1240, 336),  # dl button 文本
    (556, 382, 900, 412),  # manual
    (543, 430, 800, 456),  # dir
    (558, 506, 1010, 536), # more
]
# 图标区域（css）
ICONS = [
    (28, 8, 55, 38),                    # logo
    (1362, 10, 1448, 36),               # appbar icons
    (16, 66, 38, 250), (16, 904, 38, 928), (16, 937, 38, 961),  # sidebar icons
    (249, 146, 272, 480),               # nav icons
    (544, 227, 562, 245),               # Cpu 13
    (1041, 210, 1063, 232), (1177, 210, 1200, 232),  # head button icons
    (560, 308, 585, 333), (1162, 310, 1183, 331),   # Download 18/14
    (543, 388, 558, 405), (543, 513, 558, 532),     # 三角标记
    (443, 475, 462, 492), (193, 940, 209, 956),     # 圆点
    (1441, 9, 1450, 18),                # status-mark
]

def in_rects(x, y, rects):
    cx, cy = x / 1.25, y / 1.25
    for x0, y0, x1, y1 in rects:
        if x0 <= cx <= x1 and y0 <= cy <= y1:
            return True
    return False

n_text = n_icon = n_struct = 0
struct_hot = {}
for y in range(1250):
    for x in range(2000):
        a, b = pa[x, y], pb[x, y]
        if max(abs(a[0]-b[0]), abs(a[1]-b[1]), abs(a[2]-b[2])) > 2:
            if in_rects(x, y, TEXT):
                n_text += 1
            elif in_rects(x, y, ICONS):
                n_icon += 1
            else:
                n_struct += 1
                key = (x // 50, y // 50)
                struct_hot[key] = struct_hot.get(key, 0) + 1

total = n_text + n_icon + n_struct
print(f"差异像素: {total}")
print(f"  文字（字形抗锯齿边缘）: {n_text}  ({n_text/total*100:.1f}%)")
print(f"  图标/标记（描边抗锯齿）: {n_icon}  ({n_icon/total*100:.1f}%)")
print(f"  结构（色块/边框/圆角）: {n_struct}  ({n_struct/total*100:.1f}%)")
print("结构差异热点（格50物理px）:")
for (gx, gy), n in sorted(struct_hot.items(), key=lambda kv: -kv[1])[:20]:
    print(f"  cell({gx*40:4d}-{gx*40+40:4d}css,{gy*40:4d}-{gy*40+40:4d}css)  {n}")
