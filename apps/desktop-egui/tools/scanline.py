import sys
from pathlib import Path
import numpy as np
from PIL import Image

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
card = np.asarray(Image.open(APP / 'out/skia-card.png').convert('RGB')).astype(int)
refs = {
    'chat': np.asarray(Image.open(ROOT / 'docs/pixel-ref/chat-dark.png').convert('RGB')).astype(int),
    'settings': np.asarray(Image.open(ROOT / 'docs/pixel-ref/settings-models-dark.png').convert('RGB')).astype(int),
}

def scan(refkey, y, x0, x1, step=1):
    ref = refs[refkey]
    print(f'-- y={y} x={x0}..{x1}')
    for x in range(x0, x1 + 1, step):
        a = tuple(card[y, x])
        b = tuple(ref[y, x])
        mark = ' <<<' if a != b else ''
        print(f'{x:5d} ours={a} ref={b}{mark}')

if __name__ == '__main__':
    refkey = sys.argv[1]
    y = int(sys.argv[2]); x0 = int(sys.argv[3]); x1 = int(sys.argv[4])
    step = int(sys.argv[5]) if len(sys.argv) > 5 else 1
    scan(refkey, y, x0, x1, step)
