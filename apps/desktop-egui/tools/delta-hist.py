import numpy as np
from PIL import Image
from pathlib import Path

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
TILES = [
    ('chat-panel-corner', [1446, 66, 1570, 176], 'chat'),
    ('chat-permission-pill', [1746, 101, 1878, 153], 'chat'),
    ('chat-time-text', [1666, 264, 1770, 298], 'chat'),
    ('chat-bubble-text', [1514, 304, 1796, 370], 'chat'),
    ('chat-composer-corner', [1464, 1114, 1668, 1196], 'chat'),
    ('chat-dock-pill', [694, 1124, 914, 1208], 'chat'),
    ('settings-card-corner', [646, 209, 800, 280], 'settings'),
    ('settings-download-card', [676, 334, 1290, 462], 'settings'),
    ('settings-primary-button', [1436, 374, 1566, 430], 'settings'),
]
card = np.asarray(Image.open(APP / 'out/skia-card.png').convert('RGB')).astype(int)
refs = {'chat': np.asarray(Image.open(ROOT / 'docs/pixel-ref/chat-dark.png').convert('RGB')).astype(int),
        'settings': np.asarray(Image.open(ROOT / 'docs/pixel-ref/settings-models-dark.png').convert('RGB')).astype(int)}
deltas = []
for name, (x0, y0, x1, y1), key in TILES:
    d = np.abs(card[y0:y1, x0:x1] - refs[key][y0:y1, x0:x1]).max(axis=2)
    deltas.append(d.ravel())
d = np.concatenate(deltas)
print('total', d.size, 'nonzero', int((d > 0).sum()), 'max', int(d.max()))
for t in [1, 2, 3, 4, 8, 16, 32, 64]:
    print(f'delta > {t:3d}: {int((d > t).sum()):6d}')
hist = np.bincount(d, minlength=66)
top = [(int(i), int(hist[i])) for i in range(9, 66) if hist[i] and i in list(range(9, 66))]
print('delta histogram 1..8:', [(i, int(hist[i])) for i in range(1, 9)])
print('delta >= 9:', [(i, int(hist[i])) for i in range(9, 66) if hist[i]])
