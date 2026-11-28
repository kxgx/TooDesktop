"""结构位移检查：对若干 ROI 做 ±2 设备像素整数平移，最优位移应为 (0,0)。"""
from pathlib import Path
import numpy as np
from PIL import Image

APP = Path(r'C:\Users\26959\文档\部署测试\TooDesktop-Rust\apps\desktop-egui')
ROOT = APP.parents[1]
A = np.asarray(Image.open(APP / 'out/show-editor.png').convert('RGB')).astype(int)
B = np.asarray(Image.open(ROOT / 'docs/pixel-ref/show-editor-dark.png').convert('RGB')).astype(int)
H, W = A.shape[:2]

ROIS = {
    'wordmark': (30, 10, 170, 42),
    'project-name': (200, 12, 470, 45),
    'nav-labels': (12, 60, 214, 320),
    'event-nav': (9, 280, 214, 460),
    'library-tabs': (290, 55, 660, 110),
    'library-heading': (295, 185, 500, 215),
    'action-tool-labels': (350, 265, 560, 300),
    'insert-time': (295, 430, 650, 460),
    'stage-note': (701, 810, 1150, 845),
    'preview-heading': (700, 65, 900, 92),
    'no-preview': (1090, 430, 1220, 520),
    'inspector-title': (1620, 68, 1750, 92),
    'inspector-labels': (1630, 245, 1960, 620),
    'timeline-heading': (230, 862, 520, 912),
    'ruler-ticks': (470, 928, 1999, 948),
    'track-labels': (280, 940, 464, 1120),
    'clip-label': (460, 1020, 560, 1050),
    'timeline-help': (290, 1220, 700, 1240),
    'appbar-actions': (1450, 8, 1800, 45),
    'scrollbar': (1984, 100, 2000, 700),
}

def scan(name, box):
    x0, y0, x1, y1 = box
    a = A[y0:y1, x0:x1]
    best = None
    base = int((np.abs(a - B[y0:y1, x0:x1]).max(axis=2) > 0).sum())
    for dy in range(-2, 3):
        for dx in range(-2, 3):
            b = B[y0+dy:y1+dy, x0+dx:x1+dx]
            if b.shape != a.shape:
                continue
            n = int((np.abs(a - b).max(axis=2) > 0).sum())
            if best is None or n < best[0]:
                best = (n, dx, dy)
    print(f'{name:22s} base={base:5d} best={best[0]:5d} dx={best[1]:+d} dy={best[2]:+d}')

for k, v in ROIS.items():
    scan(k, v)
