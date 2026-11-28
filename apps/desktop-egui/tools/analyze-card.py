"""验证卡差异结构分析：逐 tile 统计差异像素的连通簇（bbox/大小/最大通道差）。

用法: python tools/analyze-card.py [out/skia-card.png]
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parents[1]
TILES = [
    ("chat-panel-corner", [1446, 66, 1570, 176], "chat"),
    ("chat-permission-pill", [1746, 101, 1878, 153], "chat"),
    ("chat-time-text", [1666, 264, 1770, 298], "chat"),
    ("chat-bubble-text", [1514, 304, 1796, 370], "chat"),
    ("chat-composer-corner", [1464, 1114, 1668, 1196], "chat"),
    ("chat-dock-pill", [694, 1124, 914, 1208], "chat"),
    ("settings-card-corner", [646, 209, 800, 280], "settings"),
    ("settings-download-card", [676, 334, 1290, 462], "settings"),
    ("settings-primary-button", [1436, 374, 1566, 430], "settings"),
]


def load(path):
    return np.asarray(Image.open(path).convert("RGBA")).astype(np.int16)


def components(mask):
    h, w = mask.shape
    seen = np.zeros_like(mask, dtype=bool)
    out = []
    for y in range(h):
        for x in range(w):
            if not mask[y, x] or seen[y, x]:
                continue
            stack = [(x, y)]
            seen[y, x] = True
            pts = []
            while stack:
                cx, cy = stack.pop()
                pts.append((cx, cy))
                for dx in (-1, 0, 1):
                    for dy in (-1, 0, 1):
                        nx, ny = cx + dx, cy + dy
                        if 0 <= nx < w and 0 <= ny < h and mask[ny, nx] and not seen[ny, nx]:
                            seen[ny, nx] = True
                            stack.append((nx, ny))
            xs = [p[0] for p in pts]
            ys = [p[1] for p in pts]
            out.append({"n": len(pts), "bbox": [min(xs), min(ys), max(xs) + 1, max(ys) + 1], "pts": pts})
    return out


def main():
    card_path = sys.argv[1] if len(sys.argv) > 1 else str(APP / "out/skia-card.png")
    card = load(card_path)
    refs = {
        "chat": load(ROOT / "docs/pixel-ref/chat-dark.png"),
        "settings": load(ROOT / "docs/pixel-ref/settings-models-dark.png"),
    }
    print(f"card={card_path}")
    grand = 0
    for name, (x0, y0, x1, y1), refkey in TILES:
        ref = refs[refkey]
        a = card[y0:y1, x0:x1, :3]
        b = ref[y0:y1, x0:x1, :3]
        d = np.abs(a - b)
        mask = d.max(axis=2) > 0
        n = int(mask.sum())
        grand += n
        print(f"\n## {name}  diff={n}/{mask.size}  max={int(d.max())}")
        comps = sorted(components(mask), key=lambda c: -c["n"])
        for c in comps[:16]:
            bx, by, bx1, by1 = c["bbox"]
            md = 0
            for p in c["pts"]:
                md = max(md, int(d[p[1], p[0]].max()))
            print(f"   n={c['n']:4d} bbox=({bx},{by})-({bx1},{by1}) local_max={md}")
    print(f"\nTOTAL={grand}")


if __name__ == "__main__":
    main()
