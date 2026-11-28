"""裁剪放大：python tools/zoom.py <png> <x> <y> <w> <h> <scale> <out.png> [x2 y2 ...]"""
import sys
from PIL import Image

src = sys.argv[1]
nums = [int(v) for v in sys.argv[2:6]]
scale = int(sys.argv[6])
out = sys.argv[7]
img = Image.open(src).convert('RGB')
img = img.crop((nums[0], nums[1], nums[0] + nums[2], nums[1] + nums[3]))
img = img.resize((img.width * scale, img.height * scale), Image.NEAREST)
img.save(out)
print(out, img.size)
