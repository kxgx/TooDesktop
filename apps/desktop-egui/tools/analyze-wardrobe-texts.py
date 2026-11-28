"""逐文本节点比较「衣橱屏」渲染与参考图：ink 质心位移 + 差异像素数。

输入：out/wardrobe.png（Skia 离屏）、docs/pixel-ref/wardrobe-dark.png、out/wardrobe-texts-raw.json
输出：按差异像素排序的文本表（dx/dy 为亚像素位移的平均值估计）。
"""
import json
from pathlib import Path

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parents[3]
a = np.asarray(Image.open(ROOT / 'apps/desktop-egui/out/wardrobe.png').convert('RGB')).astype(float)
b = np.asarray(Image.open(ROOT / 'docs/pixel-ref/wardrobe-dark.png').convert('RGB')).astype(float)
texts = json.load(open(ROOT / 'apps/desktop-egui/out/wardrobe-texts-raw.json', encoding='utf-8'))['texts']

DPR = 1.25
rows = []
for t in texts:
    if not t['visible'] or t['opacity'] <= 0.01:
        continue
    ln = t['lines'][0]
    x0 = int(np.floor((ln['x'] - 3) * DPR))
    y0 = int(np.floor((ln['y'] - 4) * DPR))
    x1 = int(np.ceil((ln['x'] + ln['w'] + 3) * DPR))
    y1 = int(np.ceil((ln['y'] + ln['h'] + 4) * DPR))
    if x1 <= x0 or y1 <= y0:
        continue
    ya, yb = a[y0:y1, x0:x1], b[y0:y1, x0:x1]
    d = np.abs(ya - yb).max(axis=2)
    cnt = int((d > 0).sum())
    # 质心：用「与区域中位背景的差」的灰度做权重
    def centroid(img):
        g = img.mean(axis=2)
        bg = np.median(g)
        w = np.abs(g - bg)
        w[w < 12] = 0
        if w.sum() <= 0:
            return (0.0, 0.0, 0.0)
        ys, xs = np.mgrid[0:g.shape[0], 0:g.shape[1]]
        return ((xs * w).sum() / w.sum(), (ys * w).sum() / w.sum(), w.sum())
    ca = centroid(ya)
    cb = centroid(yb)
    rows.append((cnt, ca[0] - cb[0], ca[1] - cb[1], t['text'][:24], float(t['size'][:-2]), str(t['weight']), round(ln['x'], 2), round(ln['y'], 2), x1 - x0, y1 - y0))
rows.sort(reverse=True)
print('total text diff', sum(r[0] for r in rows))
print('%-7s %6s %6s %-26s %5s %4s %8s %8s' % ('diff', 'dx', 'dy', 'text', 'size', 'wt', 'x', 'top'))
for r in rows:
    if r[0] > 0:
        print('%-7d %+6.2f %+6.2f %-26s %5.1f %4s %8.2f %8.2f  (%dx%d)' % (r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7], r[8], r[9]))
