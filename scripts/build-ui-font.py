"""Optional asset build: fonttools==4.60.1, brotli==1.1.0; no runtime dependency."""
import argparse
from pathlib import Path
from fontTools.ttLib import TTFont
from fontTools import subset

parser = argparse.ArgumentParser()
parser.add_argument('source', help='Official NotoSansSC[wght].ttf')
parser.add_argument('--output', default='apps/desktop/renderer/src/fonts/TooDesktopSans.woff2')
args = parser.parse_args()
font = TTFont(args.source)
options = subset.Options()
options.flavor = 'woff2'
options.name_IDs = ['*']
subsetter = subset.Subsetter(options=options)
subsetter.populate(unicodes=list(range(0x20, 0x250)) + list(range(0x2000, 0x3100)) + list(range(0x3400, 0xa000)) + list(range(0xff00, 0xfff0)))
subsetter.subset(font)
font.flavor = 'woff2'
Path(args.output).parent.mkdir(parents=True, exist_ok=True)
font.save(args.output)
print(f'{args.output}: {Path(args.output).stat().st_size} bytes')
