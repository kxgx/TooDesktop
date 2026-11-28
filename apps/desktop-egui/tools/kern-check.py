"""从 GPOS 取 kern 对，复算一行文本的 HarfBuzz 风格前进量，和 DOM 逐字 x 对照。
用法: python tools/kern-check.py <woff2> <dom.json> <line-key>
"""
import json
import sys
from pathlib import Path
from fontTools.ttLib import TTFont

APP = Path(__file__).resolve().parent.parent


def load_kern(path):
    font = TTFont(path)
    cmap = font.getBestCmap()
    hmtx = font['hmtx']
    upem = font['head'].unitsPerEm
    gpos = font['GPOS'].table
    kern = {}

    def value_record(vr):
        return (getattr(vr, "XAdvance", 0), getattr(vr, "XPlacement", 0)) if vr else (0, 0)

    for lookup in gpos.LookupList.Lookup:
        if lookup.LookupType != 2:
            continue
        for st in lookup.SubTable:
            if st.Format == 1:
                cov = st.Coverage.glyphs
                for i, g1 in enumerate(cov):
                    ps = st.PairSet[i]
                    for pvr in ps.PairValueRecord:
                        g2 = pvr.SecondGlyph
                        xa, xp = value_record(pvr.Value1)
                        xa2, xp2 = value_record(pvr.Value2)
                        kern[(g1, g2)] = (xa + (xa2 or 0), xp, xp2)
            elif st.Format == 2:
                cov = set(st.Coverage.glyphs)
                cd1 = st.ClassDef1.classDefs if st.ClassDef1 else {}
                cd2 = st.ClassDef2.classDefs if st.ClassDef2 else {}
                m = st.Class1Record
                for g1 in cov:
                    c1 = cd1.get(g1, 0)
                    rec = m[c1]
                    for g2, c2 in cd2.items():
                        if c2 == 0:
                            continue
                        pvr = rec.Class2Record[c2]
                        xa, xp = value_record(pvr.Value1)
                        xa2, xp2 = value_record(pvr.Value2)
                        kern[(g1, g2)] = (xa + (xa2 or 0), xp, xp2)
    return font, cmap, hmtx, upem, kern


def main():
    font, cmap, hmtx, upem, kern = load_kern(sys.argv[1])
    d = json.load(open(sys.argv[2], encoding='utf-8'))
    t = d['texts'][sys.argv[3]]
    size = float(t['font']['size'].rstrip('px'))
    chars = [c['ch'] for c in t['chars']]
    xs = [c['rect']['x'] for c in t['chars']]
    # 只取同一行的前缀（x 递增）
    pen = xs[0]
    print('idx ch  dom_x     calc_x    d(calc-dom)  adv  kern  gpair')
    line = [0]
    for i in range(1, len(chars)):
        if xs[i] <= xs[i - 1]:
            break
        line.append(i)
    for i in line:
        ch = chars[i]
        g = cmap.get(ord(ch))
        gp = cmap.get(ord(chars[i - 1])) if i > 0 else None
        advp = hmtx[gp][0] / upem * size if gp else 0
        k = 0
        if i > 0 and gp and g:
            k = kern.get((gp, g), (0, 0, 0))[0] / upem * size
        if i > 0:
            pen += advp + k
        adv = hmtx[g][0] / upem * size if g else 0
        print(f'{i:3d} {ch!r} {xs[i]:9.4f} {pen:9.4f} {pen - xs[i]:+9.4f} {adv:7.3f} {k:6.3f}')


if __name__ == '__main__':
    main()


