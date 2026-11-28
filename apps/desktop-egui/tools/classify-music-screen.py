"""「音乐模式」屏差异分类（实际渲染 vs 参考图）与差异强度直方图。

分类按设备像素 ROI 归属：弹窗内细分 text / icon / arc / border / other，
弹窗外的 58% 压暗底图单列（继承「衣橱 / 角色主页」屏已验收残差）。

用法（apps/desktop-egui 下）：
    python tools/classify-music-screen.py out/music-mode.png [out/music-mode-classify.txt]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
ACTUAL = Path(sys.argv[1]) if len(sys.argv) > 1 else APP / "out/music-mode.png"
REF = ROOT / "docs/pixel-ref/music-mode-dark.png"
OUT = Path(sys.argv[2]) if len(sys.argv) > 2 else APP / "out/music-mode-classify.txt"

A = np.asarray(Image.open(ACTUAL).convert("RGB")).astype(np.int16)
B = np.asarray(Image.open(REF).convert("RGB")).astype(np.int16)
D = np.abs(A - B).max(axis=2)
H, W = D.shape

# 弹窗 border-box（设备像素）
DIALOG = (675, 425, 1325, 825)

TEXT = {
    "eyebrow": (704, 442, 800, 466),
    "dialog-h2": (704, 466, 800, 496),
    "controls-title": (748, 532, 850, 570),
    "controls-subtitle": (748, 574, 952, 602),
    "enter-label": (742, 632, 850, 657),
    "manage-label": (905, 632, 990, 657),
    "note": (700, 680, 1022, 706),
    "preference-label": (700, 748, 840, 780),
    "preference-small": (700, 780, 1038, 806),
    "check-mark": (1281, 772, 1294, 785),
}
ICON = {
    "disc3": (700, 552, 738, 590),
    "close-x": (1258, 454, 1286, 481),
    "play": (714, 632, 740, 658),
    "settings2": (878, 632, 906, 660),
}
# 圆角/圆弧（按钮四角、复选框圆盘；避开对勾墨迹）
ARC = {
    "primary-tl": (702, 623, 722, 645),
    "primary-tr": (833, 623, 853, 645),
    "primary-bl": (702, 645, 722, 667),
    "primary-br": (833, 645, 853, 667),
    "checkbox-rim": (1277, 767, 1299, 789),
}
# 1 设备像素线/边框
LINES = {
    "dialog-top": ((675, 425, 1325, 426),),
    "dialog-bottom": ((675, 824, 1325, 825),),
    "dialog-left": ((675, 425, 676, 825),),
    "dialog-right": ((1324, 425, 1325, 825),),
    "header-border": ((676, 513, 1325, 514),),
    "preference-border": ((675, 732, 1325, 733),),
}
# 按钮粉底（排除文字/图标后）
FILL = {"primary-fill": (704, 625, 851, 665)}


def rect_mask(mask, x0, y0, x1, y1):
    mask[y0:y1, x0:x1] = True


def main():
    txt = np.zeros((H, W), bool)
    ico = np.zeros((H, W), bool)
    arc = np.zeros((H, W), bool)
    lin = np.zeros((H, W), bool)
    fill = np.zeros((H, W), bool)
    for box in TEXT.values():
        rect_mask(txt, *box)
    for box in ICON.values():
        rect_mask(ico, *box)
    for box in ARC.values():
        rect_mask(arc, *box)
    for segs in LINES.values():
        for box in segs:
            rect_mask(lin, *box)
    for box in FILL.values():
        rect_mask(fill, *box)
    # 对勾算文字，优先级最高；图标优先于弧线；线条优先于填充
    cat = np.full((H, W), "other", dtype=object)
    inside = np.zeros((H, W), bool)
    rect_mask(inside, *DIALOG)
    cat[inside] = "dialog-other"
    cat[fill] = "button-fill"
    cat[lin] = "border"
    cat[arc] = "arc"
    cat[txt] = "text"
    cat[ico] = "icon"
    cat[~inside] = "backdrop"

    rows = int((D > 0).sum())
    order = ["text", "icon", "arc", "border", "button-fill", "dialog-other", "backdrop"]
    lines = []
    lines.append(f"actual={ACTUAL}")
    lines.append(f"ref={REF}")
    lines.append(f"容差 0 差异 {rows} / {H * W}（{rows / (H * W) * 100:.4f}%）")
    lines.append(f"弹窗区差异 {int(((D > 0) & inside).sum())} / 260000；弹窗外 {int(((D > 0) & ~inside).sum())}")
    lines.append("")
    lines.append(f"{'类别':14s} {'差异像素':>8s} {'占比':>9s} {'最大差':>6s}")
    for key in order:
        m = (D > 0) & (cat == key)
        n = int(m.sum())
        mx = int(D[m].max()) if n else 0
        lines.append(f"{key:14s} {n:8d} {n / (H * W) * 100:8.4f}% {mx:6d}")
    lines.append("")
    lines.append("细分（>0，已按最终类别去重）：")
    for group, table in (("text", TEXT), ("icon", ICON), ("arc", ARC), ("border", LINES)):
        for name, box in table.items():
            m = np.zeros((H, W), bool)
            if group == "border":
                for x0, y0, x1, y1 in box:
                    rect_mask(m, x0, y0, x1, y1)
            else:
                rect_mask(m, *box)
            gate = (cat == group) & (D > 0) & m
            n = int(gate.sum())
            if n:
                lines.append(f"  {group}:{name:20s} {n:6d}  max={int(D[gate].max())}")
    vals = D[D > 0]
    lines.append("")
    lines.append("差异强度直方图：")
    bins = [(1, 1), (2, 4), (5, 16), (17, 64), (65, 255)]
    for lo, hi in bins:
        n = int(((vals >= lo) & (vals <= hi)).sum())
        lines.append(f"  delta={lo}-{hi}: {n}（{n / max(1, len(vals)) * 100:.2f}%）")
    lines.append(f"  max delta = {int(vals.max())}；delta=1 占 {(vals == 1).mean() * 100:.2f}%")
    text = "\n".join(lines)
    print(text)
    OUT.write_text(text + "\n", encoding="utf-8")
    print(f"\n写出 {OUT}")


if __name__ == "__main__":
    main()
