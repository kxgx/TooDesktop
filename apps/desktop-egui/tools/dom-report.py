import json, sys

d = json.load(open(sys.argv[1], encoding='utf-8'))
print(d['screen'], d['viewport'])
for k, v in d['rects'].items():
    print('rect', k, v)
for k, v in d['icons'].items():
    print('ICONS', k, len(v))
    for ic in v:
        print('  ', ic['parentClass'], ic['rect'], ic['attrs'])
        print('   style', ic['style'])
        print('   nodes', [(n['tag'], n['strokeWidthAttr'], n['strokeWidthComputed']) for n in ic['nodes']])
print('styles:')
for k, v in d['styles'].items():
    print(' ', k, v)
for k in d['texts']:
    t = d['texts'][k]
    if t and isinstance(t, dict) and 'chars' in t:
        print('TEXT', k, t['font'], len(t['chars']))
        print('  ', [(c['ch'], c['rect']['x'], c['rect']['w']) for c in t['chars'][:40]])
