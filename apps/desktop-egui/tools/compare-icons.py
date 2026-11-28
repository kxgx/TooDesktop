import json
import re
from pathlib import Path

APP = Path(__file__).resolve().parent.parent
dom = json.load(open(APP / 'out/dom-chat-all.json', encoding='utf-8'))
try:
    dom2 = json.load(open(APP / 'out/dom-settings-all.json', encoding='utf-8'))
    dom['svgs'] += dom2['svgs']
except FileNotFoundError:
    pass
icons = json.load(open(APP / 'assets/icons.json', encoding='utf-8'))


def pascal(kebab):
    return ''.join(p.capitalize() for p in kebab.split('-'))


for s in dom['svgs']:
    cls = s.get('cls') or ''
    m = re.search(r'lucide-([a-z0-9-]+)', cls)
    name = pascal(m.group(1)) if m else None
    ds = re.findall(r'<path d="([^"]*)"', s['outer'])
    if not ds:
        ds = re.findall(r'<rect[^>]*>', s['outer'])
    if name is None or name not in icons:
        continue
    json_ds = [p['d'] for p in icons[name]]
    same = len(ds) == len(json_ds) and all(a == b for a, b in zip(ds, json_ds))
    print(f'{name}: {"OK" if same else "DIFF"} rect={s["rect"]} n={len(ds)}/{len(json_ds)}')
    if not same:
        for i in range(max(len(ds), len(json_ds))):
            a = ds[i] if i < len(ds) else None
            b = json_ds[i] if i < len(json_ds) else None
            print('   dom :', a)
            print('   json:', b)
