"""从参考图量取若干「不能从 DOM 直接读到」的像素细节：圆点、粉线、音量滑轨等。"""
from pathlib import Path

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parents[3]
im = np.asarray(Image.open(ROOT / 'docs/pixel-ref/wardrobe-dark.png').convert('RGB')).astype(int)


def region(x0, y0, x1, y1):
    return im[y0:y1, x0:x1]


def find_color(x0, y0, x1, y1, rgb, tol=6):
    sub = region(x0, y0, x1, y1)
    m = (np.abs(sub - np.array(rgb)).max(axis=2) <= tol)
    ys, xs = np.where(m)
    if not len(ys):
        return None
    return {'n': len(ys), 'x': [int(xs.min() + x0), int(xs.max() + x0)], 'y': [int(ys.min() + y0), int(ys.max() + y0)]}


# 1) 侧栏设置黄点（warning #f3d15a）
print('settings dot', find_color(230, 1160, 270, 1195, (243, 209, 90)))
# 2) 顶栏黄点
print('appbar dot', find_color(1795, 8, 1820, 30, (243, 209, 90)))
# 3) 抽屉 tab 粉线（pink #e87191）
print('tab underline', find_color(1540, 195, 1730, 220, (232, 113, 145), tol=18))
# 4) 选中装扮格底部粉条（x 1715..1795, y 450..470）
print('tile pink bar', find_color(1710, 440, 1800, 470, (232, 113, 145), tol=18))
# 5) 音量滑轨区（x 1630..1760, y 1195..1225）
print('volume pink thumb', find_color(1630, 1195, 1760, 1230, (232, 113, 145), tol=25))
sub = region(1630, 1195, 1760, 1230)
for y in range(sub.shape[0]):
    row = sub[y]
    uniq = {tuple(c) for c in row}
    if len(uniq) < 8:
        print('volume row', 1195 + y, sorted(uniq)[:6])
# 6) 头像区域：36x36 CSS at (248.8,55.6) → dev 311..356, 69.5..114.5
print('avatar center', im[92, 333], 'ring samples', im[72, 333], im[92, 314], im[111, 333])
# 7) 1px 线位置：appbar 底线、侧栏右边线、rail 左边线、shortcuts 顶线、player 顶线
def scan_col(x, y0, y1):
    col = im[y0:y1, x]
    out = []
    for i in range(1, len(col)):
        if tuple(col[i]) != tuple(col[i - 1]):
            out.append((y0 + i, tuple(col[i - 1]), tuple(col[i])))
    return out
print('appbar bottom (x=1000):', scan_col(1000, 50, 60))
print('rail left (y=300):', [(x, tuple(im[300, x - 1]), tuple(im[300, x])) for x in range(1545, 1555)])
print('shortcuts top (x=1700):', scan_col(1700, 1008, 1018))
print('player top (x=1000):', scan_col(1000, 1166, 1176))
print('char bar bottom (x=1000):', scan_col(1000, 126, 134))
print('rail header bottom (x=1700):', scan_col(1700, 205, 215))
print('dock underline (x=700):', scan_col(700, 1130, 1140))
# 8) 分隔线颜色
print('line colors', im[54, 1000], im[300, 279], im[300, 1550], im[1010, 1700], im[1170, 1000])
# 9) 选中格粉线精确范围
sub = im[440:472, 1710:1800]
m = (np.abs(sub - np.array([232, 113, 145])).max(axis=2) <= 30)
ys, xs = np.where(m)
print('pink tile bar region', (xs.min() + 1710, xs.max() + 1710, ys.min() + 440, ys.max() + 440), 'count', len(ys))
# 10) tab 粉线精确范围
sub = im[205:216, 1578:1640]
m = (np.abs(sub - np.array([232, 113, 145])).max(axis=2) <= 30)
ys, xs = np.where(m)
print('tab pink region', (xs.min() + 1578, xs.max() + 1578, ys.min() + 205, ys.max() + 205), 'count', len(ys))
