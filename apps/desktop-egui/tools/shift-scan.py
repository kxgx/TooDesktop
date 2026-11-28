import sys
from pathlib import Path
import numpy as np
from PIL import Image

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
card = np.asarray(Image.open(sys.argv[1] if len(sys.argv) > 1 else APP / 'out/skia-card.png').convert('RGB')).astype(np.int16)
refs = {
    'chat': np.asarray(Image.open(ROOT / 'docs/pixel-ref/chat-dark.png').convert('RGB')).astype(np.int16),
    'settings': np.asarray(Image.open(ROOT / 'docs/pixel-ref/settings-models-dark.png').convert('RGB')).astype(np.int16),
}

REGIONS = {
    'dl-title': ('settings', 742, 360, 1250, 388),
    'dl-line0': ('settings', 742, 390, 1250, 415),
    'dl-line1': ('settings', 742, 415, 1000, 440),
    'dl-icon': ('settings', 700, 385, 735, 415),
    'btn-text': ('settings', 1480, 390, 1540, 410),
    'btn-icon': ('settings', 1454, 388, 1478, 410),
    'btn-left-arc': ('settings', 1438, 376, 1460, 400),
    'bubble-text': ('chat', 1538, 335, 1780, 360),
    'time-text': ('chat', 1682, 275, 1755, 292),
    'perm-icon1': ('chat', 1766, 115, 1792, 140),
    'perm-icon2': ('chat', 1838, 115, 1862, 140),
    'dock-mic-icon': ('chat', 736, 1152, 766, 1180),
    'dock-left-arc': ('chat', 700, 1128, 740, 1200),
    'dock-mic-right-arc': ('chat', 870, 1136, 910, 1200),
    'panel-arc': ('chat', 1446, 66, 1480, 100),
    'card-arc': ('settings', 646, 209, 680, 243),
    'composer-arc': ('chat', 1464, 1114, 1500, 1150),
    'perm-border': ('chat', 1746, 101, 1878, 153),
    'dl-border': ('settings', 676, 334, 1290, 462),
}

for name, (refkey, x0, y0, x1, y1) in REGIONS.items():
    ref = refs[refkey]
    a = card[y0:y1, x0:x1]
    b = ref[y0:y1, x0:x1]
    base = int((np.abs(a - b).max(axis=2) > 0).sum())
    best = []
    for dy in range(-2, 3):
        for dx in range(-2, 3):
            aa = card[y0 + dy:y1 + dy, x0 + dx:x1 + dx]
            n = int((np.abs(aa - b).max(axis=2) > 0).sum())
            best.append((n, dx, dy))
    best.sort()
    print(f'{name:20s} base={base:5d} best={best[0][0]:5d} at dx={best[0][1]:+d} dy={best[0][2]:+d}  next={best[1][0]} ({best[1][1]:+d},{best[1][2]:+d})')
