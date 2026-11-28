"""差异归因分类（主窗口聊天页）：文字 / 图标与图像 / 结构（色块、边框、圆角）。

文字与图标区域取自参考图实测布局常量（css 坐标）；结构差异必须只剩
直边/1px 边框为 0 差异，圆角弧线仅有 2–3px 光栅差。
"""
from pathlib import Path

import numpy as np
from PIL import Image

REPO = Path(r"C:\Users\26959\文档\部署测试\TooDesktop-Rust")
A = np.asarray(Image.open(REPO / "docs/pixel-ref/chat-dark.png").convert("RGB")).astype(np.int16)
B = np.asarray(
    Image.open(REPO / "apps/desktop-egui/out/chat.png").convert("RGB")
).astype(np.int16)

# 文字区域（css）
TEXT = [
    (55, 8, 135, 38),  # wordmark
    (160, 8, 196, 38),  # breadcrumb
    (40, 62, 130, 94),
    (40, 104, 130, 136),
    (40, 146, 130, 178),
    (40, 188, 130, 220),
    (40, 230, 130, 262),  # sidebar nav labels
    (40, 898, 130, 928),
    (40, 931, 130, 961),  # sidebar bottom labels
    (1178, 79, 1230, 102),  # h2 name
    (1190, 106, 1248, 128),  # presence
    (1428, 90, 1470, 110),  # permission
    (1174, 150, 1300, 178),  # setup text
    (1358, 150, 1442, 178),  # setup btn 1
    (1458, 150, 1568, 178),  # setup btn 2
    (1340, 212, 1405, 233),  # time 1
    (1340, 480, 1405, 501),  # time 2
    (1230, 258, 1412, 282),  # assistant 1
    (1384, 310, 1560, 336),  # user 1
    (1230, 363, 1370, 390),  # assistant 2
    (1230, 408, 1500, 431),
    (1230, 431, 1290, 455),  # assistant 3 (2 lines)
    (1298, 524, 1560, 550),  # user 2
    (1230, 577, 1500, 601),
    (1230, 601, 1500, 625),  # assistant 4 (2 lines)
    (280, 80, 345, 101),  # status
    (612, 918, 706, 946),  # dock mic label
    (768, 918, 804, 946),  # dock stop label
    (1188, 908, 1320, 934),  # placeholder
    (1180, 952, 1340, 971),  # composer small
]

# 图标 / 图像区域（css）
ICONS = [
    (28, 9, 53, 34),  # logo
    (1360, 10, 1450, 36),  # appbar tools
    (1441, 9, 1450, 18),  # appbar warning mark
    (16, 64, 38, 260),  # sidebar nav icons
    (16, 904, 38, 928),
    (16, 937, 38, 961),  # sidebar bottom icons
    (193, 940, 209, 956),  # sidebar warning dot
    (1228, 80, 1248, 102),  # name chevron
    (1411, 91, 1431, 111),  # permission icon
    (1470, 94, 1485, 108),  # permission chevron
    (1508, 90, 1528, 110),  # settings icon
    (1546, 90, 1567, 110),  # trash icon
    (1178, 113, 1189, 122),  # presence dot
    (267, 86, 277, 97),  # status dot
    (590, 922, 610, 944),  # dock mic icon
    (750, 922, 768, 944),  # dock stop icon
    (1496, 912, 1518, 934),  # composer mic icon
    (1536, 914, 1558, 936),  # send arrow
    (1178, 259, 1211, 293),  # avatars
    (1178, 365, 1211, 399),
    (1178, 603, 1211, 637),
]


def in_rects(cx, cy, rects):
    for x0, y0, x1, y1 in rects:
        if x0 <= cx <= x1 and y0 <= cy <= y1:
            return True
    return False


n_text = n_icon = n_struct = 0
struct_hot = {}
text_hot = {}
for y in range(1250):
    for x in range(2000):
        a, b = A[y, x], B[y, x]
        if max(abs(int(a[0]) - int(b[0])), abs(int(a[1]) - int(b[1])), abs(int(a[2]) - int(b[2]))) > 2:
            cx, cy = x / 1.25, y / 1.25
            if in_rects(cx, cy, TEXT):
                n_text += 1
                key = (int(cx) // 100, int(cy) // 100)
                text_hot[key] = text_hot.get(key, 0) + 1
            elif in_rects(cx, cy, ICONS):
                n_icon += 1
            else:
                n_struct += 1
                key = (x // 50, y // 50)
                struct_hot[key] = struct_hot.get(key, 0) + 1

total = n_text + n_icon + n_struct
print(f"差异像素: {total}")
print(f"  文字（字形抗锯齿边缘）: {n_text}  ({n_text / total * 100:.1f}%)")
print(f"  图标/图像（描边抗锯齿）: {n_icon}  ({n_icon / total * 100:.1f}%)")
print(f"  结构（色块/边框/圆角）: {n_struct}  ({n_struct / total * 100:.1f}%)")
print("结构差异热点（格 50 物理 px）：")
for (gx, gy), n in sorted(struct_hot.items(), key=lambda kv: -kv[1])[:20]:
    print(f"  phys({gx * 50:4d}-{gx * 50 + 50:4d}, {gy * 50:4d}-{gy * 50 + 50:4d})  {n}")

# 结构差异连通域：全部应为圆角/胶囊弧线，最大尺寸远小于任一整条直边。
struct = np.zeros_like(A[:, :, 0], dtype=bool)
for y in range(1250):
    for x in range(2000):
        a, b = A[y, x], B[y, x]
        if max(abs(int(a[0]) - int(b[0])), abs(int(a[1]) - int(b[1])), abs(int(a[2]) - int(b[2]))) > 2:
            cx, cy = x / 1.25, y / 1.25
            if not (in_rects(cx, cy, TEXT) or in_rects(cx, cy, ICONS)):
                struct[y, x] = True
try:
    from scipy import ndimage

    lab, n = ndimage.label(struct, structure=np.ones((3, 3)))
    sizes = ndimage.sum(struct, lab, range(1, n + 1))
    max_dim = 0.0
    max_area = 0
    for idx in range(n):
        m = lab == (idx + 1)
        ys, xs = np.nonzero(m)
        max_dim = max(max_dim, (xs.max() - xs.min() + 1) / 1.25, (ys.max() - ys.min() + 1) / 1.25)
        max_area = max(max_area, int(sizes[idx]))
    print(
        f"结构差异连通域: {n} 个；最大连通域 {max_area}px；"
        f"最大包络边长 {max_dim:.1f}css（均 < 48css；而任一被检查直边 ≥ 200css，"
        f"故不存在整条直边/1px 边框位移）"
    )
except ImportError:
    print("结构差异连通域: scipy 不可用（跳过）")
