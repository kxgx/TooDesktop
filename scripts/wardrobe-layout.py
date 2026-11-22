"""Measure alpha bounds only; original approved PNGs are never rewritten."""
from pathlib import Path
from PIL import Image
import json

root = Path(__file__).resolve().parents[1]
result = {}
existing = json.loads((root / 'resources/characters/wardrobe-layout.json').read_text(encoding='utf-8'))
for path in sorted((root / 'resources/characters/outfits').glob('collection-*/*-pose.png')):
    with Image.open(path) as image:
        alpha = image.getchannel('A').point(lambda a: 255 if a > 16 else 0)
        w, h = image.size
        upper = alpha.crop((0, int(h * .24), w, int(h * .47))).getbbox()
        lower = alpha.crop((0, int(h * .64), w, int(h * .90))).getbbox()
        bounds = {'upperRight': upper[2] / w if upper else .75, 'lowerLeft': lower[0] / w if lower else .25}
    decor = path.with_name(path.name.replace('-pose', '-decor'))
    if not decor.exists() and decor.with_suffix('.svg').exists():
        result[path.name] = {**bounds, 'props': existing[path.name]['props']}
        continue
    with Image.open(decor) as image:
        alpha = image.getchannel('A').point(lambda a: 255 if a > 16 else 0)
        w, h = image.size
        # Find a clean separation near the middle, so no object is sliced at 50%.
        split = min(range(int(h * .36), int(h * .64)), key=lambda y: (sum(alpha.crop((0, y, w, y + 1)).getdata()), abs(y - h / 2)))
        crops = []
        for y0, y1 in [(0, split), (split, h)]:
            box = alpha.crop((0, y0, w, y1)).getbbox()
            if not box:
                raise ValueError(f'Missing prop in {path.name}')
            x, y, right, bottom = box
            x, y, right, bottom = max(0, x - 3), max(y0, y + y0 - 3), min(w, right + 3), min(y1, bottom + y0 + 3)
            crops.append({'x': x / w, 'y': y / h, 'width': (right - x) / w, 'height': (bottom - y) / h, 'aspect': (right - x) / (bottom - y)})
    result[path.name] = {**bounds, 'props': crops}
(root / 'resources/characters/wardrobe-layout.json').write_text(json.dumps(result, indent=2) + '\n', encoding='utf-8')
print(f'Measured {len(result)} unchanged pose/decor sets.')
