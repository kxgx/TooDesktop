import sys
from pathlib import Path
from fontTools.ttLib import TTFont

APP = Path(__file__).resolve().parent.parent
FONTS = APP / 'assets/fonts'
chars = '对话、听懂你说话TA的声音20.1GB约34分钟存到模型文件夹图零零早上好呀今天想做点什么开始语音聊天只聊天'
for f in sorted(FONTS.glob('*.woff2')):
    try:
        font = TTFont(f)
    except Exception as e:
        print(f.name, 'ERR', e)
        continue
    name = font['name'].getDebugName(4)
    upem = font['head'].unitsPerEm
    cmap = font.getBestCmap()
    hmtx = font['hmtx']
    covered = sum(1 for c in chars if ord(c) in cmap)
    print(f'{f.name}: name={name!r} upem={upem} glyphs={font["maxp"].numGlyphs} covered={covered}/{len(chars)}')
    for c in 'TA0.1对的话的零':
        if ord(c) in cmap:
            g = cmap[ord(c)]
            adv, lsb = hmtx[g]
            print(f'   {c!r} glyph={g} adv={adv} -> {adv / upem:.6f}em  @13px={adv / upem * 13:.4f} @12px={adv / upem * 12:.4f} @11px={adv / upem * 11:.4f}')
        else:
            print(f'   {c!r} NOT COVERED')
