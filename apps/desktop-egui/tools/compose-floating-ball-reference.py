# 把原版两个透明窗口截图合成为 2000×1250 的悬浮球屏参考图。
#
# 真实桌面背景不可复刻（原版悬浮球是桌面分层窗口，底图是用户壁纸）；这里用 Studio v6
# 的 --shell #141416 作为「桌面」纯色底，其余像素全部来自原版窗口实拍：
#   - 面板窗口 400×480 CSS @125% = 500×600 设备像素，放在 (1470,535)
#   - 悬浮球窗口内 56×56 CSS 圆域（原窗口 400×548，球在 (344,492)），放在 (1900,1150)
# 位置按原版 interaction-geometry 的默认位置（1600×1000 工作区、右下 24px 边距、
# 面板右对齐 → 面板 left=1176 top=428，球 left=1520 top=920；×1.25 得设备像素）。
from PIL import Image

repo = r'C:\Users\26959\文档\部署测试\TooDesktop-Rust'
out = repo + r'\apps\desktop-egui\out'
shell = (0x14, 0x14, 0x16, 255)

canvas = Image.new('RGBA', (2000, 1250), shell)

panel = Image.open(out + r'\floating-ball-panel.png').convert('RGBA')
assert panel.size == (500, 600), panel.size
canvas.alpha_composite(panel, (1470, 535))

orb = Image.open(out + r'\floating-ball-orb.png').convert('RGBA')
orb_crop = orb.crop((430, 615, 500, 685))  # .interaction-orb 在窗口内的设备像素矩形
assert orb_crop.size == (70, 70)
canvas.alpha_composite(orb_crop, (1900, 1150))

ref = repo + r'\docs\pixel-ref\floating-ball-dark.png'
canvas.convert('RGB').save(ref)
print('saved', ref, canvas.size)
