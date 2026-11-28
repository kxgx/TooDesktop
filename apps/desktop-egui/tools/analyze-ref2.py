"""参考图素分析 2：按钮/边框/标记的精确物理像素包围盒（供几何标定）。"""
from pathlib import Path
from PIL import Image

REPO = Path(r"C:\Users\26959\文档\部署测试\TooDesktop-Rust")
im = Image.open(REPO / "docs/pixel-ref/settings-models-dark.png").convert("RGB")
px = im.load()


def bbox(color, rect_css, tol=8):
    """在 css 矩形内找接近 color 的像素包围盒（返回物理坐标 + css 坐标）。"""
    x0, y0, x1, y1 = [int(round(v * 1.25)) for v in rect_css]
    minx, miny, maxx, maxy = 10**9, 10**9, -1, -1
    n = 0
    for y in range(y0, y1):
        for x in range(x0, x1):
            c = px[x, y]
            if all(abs(c[k] - color[k]) <= tol for k in range(3)):
                n += 1
                minx, miny = min(minx, x), min(miny, y)
                maxx, maxy = max(maxx, x), max(maxy, y)
    if maxx < 0:
        return None
    return dict(n=n, phys=(minx, miny, maxx, maxy), css=tuple(round(v / 1.25, 2) for v in (minx, miny, maxx + 1, maxy + 1)))


def runs_in_row(color, y_css, x0_css, x1_css, tol=8):
    """某 css 行上匹配颜色的连续 x 段（物理坐标）。"""
    y = int(round(y_css * 1.25))
    out, start = [], None
    for x in range(int(round(x0_css * 1.25)), int(round(x1_css * 1.25))):
        c = px[x, y]
        ok = all(abs(c[k] - color[k]) <= tol for k in range(3))
        if ok and start is None:
            start = x
        elif not ok and start is not None:
            out.append((start, x - 1))
            start = None
    if start is not None:
        out.append((start, int(round(x1_css * 1.25)) - 1))
    return out


def col_profile(x0_css, y0_css, x1_css, y1_css, thresh=60):
    """列墨迹剖面：哪些物理列有墨迹。"""
    X0, Y0, X1, Y1 = [int(round(v * 1.25)) for v in (x0_css, y0_css, x1_css, y1_css)]
    cols = []
    for x in range(X0, X1):
        n = 0
        for y in range(Y0, Y1):
            r, g, b = px[x, y]
            if max(r, g, b) > thresh:
                n += 1
        cols.append((x, n))
    return cols


def segs(profile, min_n=1):
    out, start = [], None
    for x, n in profile:
        if n >= min_n and start is None:
            start = x
        elif n < min_n and start is not None:
            out.append((start, x - 1))
            start = None
    if start is not None:
        out.append((start, profile[-1][0]))
    return out


print("== head 按钮边框 line-strong #414149 ==")
print(" 打开模型文件夹/重新检测 bbox:", bbox((0x41, 0x41, 0x49), (1000, 195, 1270, 250)))
print("== 下载卡边框 accent-text #f5a3bc ==")
print(" bbox:", bbox((0xF5, 0xA3, 0xBC), (540, 268, 1270, 375), tol=10))
print("== primary 按钮 primary-bg #f08aa8 ==")
print(" 开始下载 bbox:", bbox((0xF0, 0x8A, 0xA8), (1100, 295, 1265, 360), tol=10))
print("== 焦点环 focus #7ecef4 ==")
print(" bbox:", bbox((0x7E, 0xCE, 0xF4), (225, 300, 480, 400), tol=24))
print("== 设置导航 active 底 accent-wash #35252e ==")
print(" bbox:", bbox((0x35, 0x25, 0x2E), (230, 310, 480, 400), tol=4))
print("== sidebar 底 设置 active 底 accent-wash ==")
print(" bbox:", bbox((0x35, 0x25, 0x2E), (0, 925, 224, 970), tol=4))
print("== status-mark warning #f3d15a（appbar）==")
print(" bbox:", bbox((0xF3, 0xD1, 0x5A), (1420, 5, 1455, 40), tol=30))
print("== settings-dot warning（nav 关于与诊断）==")
print(" bbox:", bbox((0xF3, 0xD1, 0x5A), (400, 450, 480, 515), tol=30))
print("== settings-dot warning（sidebar 设置）==")
print(" bbox:", bbox((0xF3, 0xD1, 0x5A), (150, 930, 215, 965), tol=30))

print("\n== manual summary 行：列墨迹段（找三角与文字起点）==")
print(" segs:", segs(col_profile(540, 383, 700, 408), min_n=1))
print("== more summary 行：列墨迹段 ==")
print(" segs:", segs(col_profile(518, 507, 700, 535), min_n=1))
print("== wordmark 文本列段（x 52..140 css）==")
print(" segs:", segs(col_profile(52, 8, 140, 36), min_n=1))

print("\n== 下载卡 small 第一行/第二行墨迹行（x 593..1160 css）==")
rows = []
for y in range(int(round(305 * 1.25)), int(round(360 * 1.25))):
    n = 0
    for x in range(int(round(593 * 1.25)), int(round(1160 * 1.25))):
        r, g, b = px[x, y]
        if max(r, g, b) > 60:
            n += 1
    rows.append((y, n))
print(" 墨迹行段:", segs([(y, n) for y, n in rows]))

print("\n== header p 两行墨迹行段（x 524..1284）==")
rows = []
for y in range(int(round(110 * 1.25)), int(round(160 * 1.25))):
    n = 0
    for x in range(int(round(524 * 1.25)), int(round(1284 * 1.25))):
        r, g, b = px[x, y]
        if max(r, g, b) > 60:
            n += 1
    rows.append((y, n))
print(" 墨迹行段:", segs([(y, n) for y, n in rows]))
print(" 第一行墨迹列段:", segs(col_profile(524, 118, 1284, 137), min_n=1)[:3], "...", segs(col_profile(524, 118, 1284, 137), min_n=1)[-3:])
print(" 第二行墨迹列段:", segs(col_profile(524, 144, 1284, 163), min_n=1)[:3], "...", segs(col_profile(524, 144, 1284, 163), min_n=1)[-3:])
