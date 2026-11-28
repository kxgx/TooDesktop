"""参考图素分析：确定 1px 边框的实际物理像素位置、文本墨迹行范围（供基线标定）。

用法: python tools/analyze-ref.py
"""
from pathlib import Path
from PIL import Image

REPO = Path(r"C:\Users\26959\文档\部署测试\TooDesktop-Rust")
IMG = REPO / "docs/pixel-ref/settings-models-dark.png"

im = Image.open(IMG).convert("RGB")
W, H = im.size
px = im.load()
print(f"image {W}x{H}")


def row_colors(x, y0, y1):
    return [(y, px[x, y]) for y in range(y0, y1)]


def col_colors(y, x0, x1):
    return [(x, px[x, y]) for x in range(x0, x1)]


def find_lines(axis, fixed, lo, hi, base=None, tol=6):
    """扫描找与 base 色接近的1px线所在坐标。axis='v' 扫竖线（x 方向），'h' 扫横线。"""
    hits = []
    for i in range(lo, hi):
        c = px[i, fixed] if axis == "v" else px[fixed, i]
        if base is None:
            continue
        if all(abs(c[k] - base[k]) <= tol for k in range(3)):
            hits.append((i, c))
    return hits


# ---- 1. 竖向 1px 边框（--line #303034）：侧栏右边 x=224css、设置导航右边 x=484css、卡片左边 x=524css ----
print("\n-- 竖线（y=600 物理行，颜色 #303034 附近）--")
for x, c in find_lines("v", 750, 260, 720, (0x30, 0x30, 0x34)):
    print(f"  x={x}  css={x/1.25:.2f}  {c}")

# ---- 2. 横向 1px 边框：appbar 底 y=44css；卡片顶 y=174.6css ----
print("\n-- 横线（x=800 物理列）--")
for y, c in find_lines("h", 1000, 40, 70, (0x30, 0x30, 0x34)):
    print(f"  y={y}  css={y/1.25:.2f}  {c}")

# ---- 3. 文本墨迹行范围：给定 css 矩形，输出每行墨迹（亮度>阈值）起止 ----
def ink_rows(x0, y0, x1, y1, thresh=60):
    """css 坐标矩形 → 物理行列墨迹统计"""
    X0, Y0, X1, Y1 = [int(round(v * 1.25)) for v in (x0, y0, x1, y1)]
    rows = []
    for y in range(Y0, Y1):
        n = 0
        for x in range(X0, X1):
            r, g, b = px[x, y]
            if max(r, g, b) > thresh:
                n += 1
        rows.append((y, n))
    return rows


def summarize(label, rect, thresh=60):
    rows = ink_rows(*rect, thresh=thresh)
    ys = [y for y, n in rows if n > 0]
    if not ys:
        print(f"{label}: 无墨迹")
        return
    # 找连续段
    segs = []
    s = ys[0]
    for a, b in zip(ys, ys[1:]):
        if b > a + 1:
            segs.append((s, a))
            s = b
    segs.append((s, ys[-1]))
    print(f"{label}: 墨迹物理行段 {segs}  (css {segs[0][0]/1.25:.2f}..{(segs[-1][1]+1)/1.25:.2f})")


print("\n-- 文本墨迹行（物理行号）--")
summarize('h2 模型', (524, 76, 620, 109))
summarize('header p', (524, 109, 1284, 157))
summarize('nav h1 设置', (232, 72, 320, 105))
summarize('0/7 已就绪', (546.8, 195.4, 700, 218))
summarize('hw line', (566, 218, 1100, 240))
summarize('下载卡 strong', (585, 288, 800, 311))
summarize('下载卡 small 两行', (585, 311, 1250, 353))
summarize('manual summary', (546.8, 379.6, 900, 411))
summarize('dir', (546.8, 433.1, 900, 451))
summarize('more summary', (524, 489.9, 950, 554))
summarize('wordmark', (16, 0, 150, 44))
summarize('breadcrumb 设置', (164, 0, 200, 44))
