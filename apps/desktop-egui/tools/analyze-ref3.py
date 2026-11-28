"""参考图素分析 3：下载卡逐行墨迹剖面 + 摘要三角形几何。"""
from pathlib import Path
from PIL import Image

REPO = Path(r"C:\Users\26959\文档\部署测试\TooDesktop-Rust")
im = Image.open(REPO / "docs/pixel-ref/settings-models-dark.png").convert("RGB")
px = im.load()

def row_profile(x0_css, y0_css, x1_css, y1_css, thresh=60):
    X0, Y0, X1, Y1 = [int(round(v * 1.25)) for v in (x0_css, y0_css, x1_css, y1_css)]
    return [(y, sum(1 for x in range(X0, X1) if max(px[x, y]) > thresh)) for y in range(Y0, Y1)]

def col_profile(x0_css, y0_css, x1_css, y1_css, thresh=60):
    X0, Y0, X1, Y1 = [int(round(v * 1.25)) for v in (x0_css, y0_css, x1_css, y1_css)]
    return [(x, sum(1 for y in range(Y0, Y1) if max(px[x, y]) > thresh)) for x in range(X0, X1)]

def show(name, prof):
    print(name)
    for i, n in prof:
        if n:
            print(f"   {i} ({i/1.25:.2f}css): {'#' * min(n, 60)} {n}")

# 下载卡内部：strong 行 + small 两行（x 590..1140 避开按钮）
show("== download div 行剖面 x590..1140 y285..360css ==", row_profile(590, 285, 1140, 360))
# 只看 strong x 593..690
show("== strong 列区 x593..690 ==", row_profile(593, 285, 690, 360))
# small 第一行右端（找换行点）：行 1 y 313..333css 列段
r1 = col_profile(590, 313, 1150, 333)
segs, start = [], None
for x, n in r1:
    if n and start is None:
        start = x
    elif not n and start is not None:
        segs.append((start, x - 1)); start = None
if start is not None:
    segs.append((start, r1[-1][0]))
print("== small 行1 列段 (css):", [(round(a/1.25,1), round((b+1)/1.25,1)) for a, b in segs])
r2 = col_profile(590, 333, 1150, 353)
segs, start = [], None
for x, n in r2:
    if n and start is None:
        start = x
    elif not n and start is not None:
        segs.append((start, x - 1)); start = None
if start is not None:
    segs.append((start, r2[-1][0]))
print("== small 行2 列段 (css):", [(round(a/1.25,1), round((b+1)/1.25,1)) for a, b in segs])

# manual summary 三角形：列 683..692 的行剖面
show("== manual 三角形 x683..693 行剖面 ==", col_profile(683, 480, 693, 510))  # dummy
show("== manual 三角形 行剖面 ==", row_profile(680, 480, 696, 510))
show("== more 三角形 行剖面 ==", row_profile(680, 638, 697, 668))

# 三角形形状：逐行列段
for y0, y1, label in ((480, 510, "manual"), (638, 668, "more")):
    print(f"== {label} 三角逐行 ==")
    for y in range(y0, y1):
        runs, start = [], None
        for x in range(678, 700):
            n = max(px[x, y]) > 60
            if n and start is None:
                start = x
            elif not n and start is not None:
                runs.append((start, x - 1)); start = None
        if start is not None:
            runs.append((start, 699))
        if runs:
            print(f"   y={y} ({y/1.25:.2f}): {runs}")

# summary 文字起点与基线标定（manual 文本 x>=698）
show("== manual 文本行剖面 x698..1000 ==", row_profile(698, 480, 1000, 510))
show("== more 文本行剖面 x698..1000 ==", row_profile(698, 638, 1000, 668))
