from PIL import Image
import numpy as np

APP = r'C:\Users\26959\文档\部署测试\TooDesktop-Rust\apps\desktop-egui'
REF = r'C:\Users\26959\文档\部署测试\TooDesktop-Rust\docs\pixel-ref\floating-ball-dark.png'
A = np.asarray(Image.open(APP + r'\out\floating-ball.png').convert('RGB')).astype(np.int16)
B = np.asarray(Image.open(REF).convert('RGB')).astype(np.int16)
D = np.abs(A - B).max(axis=2)
OX, OY = 1470, 535


def box(lx, ly, lw, lh, mx=4, my=4):
    return (int(OX + lx * 1.25) - mx, int(OY + ly * 1.25) - my, int(OX + (lx + lw) * 1.25) + mx, int(OY + (ly + lh) * 1.25) + my)


REGIONS = {
    'panel-border': [(1470, 533, 1970, 537), (1468, 537, 1472, 1133), (1968, 537, 1972, 1133), (1470, 1131, 1970, 1136)],
    'tab-pressed-bg': [box(216.2, 8.4, 42, 28, 1, 1)],
    'text:title': [box(12.8, 13.4, 36, 18)],
    'text:tabs': [box(225.2, 13.4, 24, 18), box(272.2, 13.4, 24, 18), box(319.2, 13.4, 24, 18), box(366.2, 13.4, 12, 18)],
    'text:clear': [box(340.2, 54.8, 40, 15)],
    'icon:welcome': [box(187.5, 134.7, 25, 25, 3, 3)],
    'text:welcome': [box(132.5, 172.7, 135, 22.5)],
    'text:welcome-sub': [box(106.5, 208.2, 187, 18.7)],
    'line:composer': [box(0.8, 304.2, 398.4, 0.8, 2, 2)],
    'text:phase': [box(12.8, 314, 120, 15)],
    'textarea-border': [box(12.8, 336, 334.4, 1, 2, 2), box(12.8, 386.6, 334.4, 1, 2, 2)],
    'textarea-fill': [box(20, 345, 320, 40)],
    'text:placeholder': [box(21.6, 343.8, 150, 18)],
    'send-button': [box(355.2, 355.6, 32, 32, 2, 2)],
    'icon:send': [box(363.7, 364.1, 15, 15, 2, 2)],
    'text:voice': [box(37.8, 399.85, 44, 16.5)],
    'icon:mic': [box(18.8, 401.1, 14, 14, 2, 2)],
    'icon:volume': [box(299.2, 402.1, 12, 12, 2, 2)],
    'text:voice-hint': [box(315.2, 401.35, 72, 13.5)],
    'tools-border': [(1471, 1072, 1969, 1073), (1471, 1133, 1969, 1135), (1470, 1072, 1472, 1134), (1968, 1072, 1970, 1134)],
    'text:open-app': [box(16.6, 446.15, 85.575, 16.5)],
    'text:hide-ball': [box(328.4, 446.15, 55, 16.5)],
    'orb:circle-bg': [(1900, 1150, 1970, 1220)],
    'orb:portrait': [box(6, 6, 44, 44, 1, 1)],
}

# 把 panel 局部坐标映射到整屏（orb 区域用 ORB 原点）
def dev_orb(lx, ly, lw, lh, m=4):
    return (int(1900 + lx * 1.25) - m, int(1150 + ly * 1.25) - m, int(1900 + (lx + lw) * 1.25) + m, int(1150 + (ly + lh) * 1.25) + m)


REGIONS['orb:ring-track-arc'] = [dev_orb(1, 1, 54, 54, 1)]
REGIONS['orb:portrait'] = [dev_orb(6, 6, 44, 44, 1)]

claimed = np.zeros_like(D, bool)
covered = 0
print(f"{'region':24s} {'diff':>6s} {'max':>4s} {'sum':>7s}")
for name, rects in REGIONS.items():
    n = mx = sm = 0
    for (x0, y0, x1, y1) in rects:
        reg = D[y0:y1, x0:x1]
        m = (reg > 0) & ~claimed[y0:y1, x0:x1]
        n += int(m.sum()); mx = max(mx, int(reg.max()) if reg.size else 0); sm += int(reg.sum())
        claimed[y0:y1, x0:x1] |= (reg > 0)
    covered += n
    print(f'{name:24s} {n:6d} {mx:4d} {sm:7d}')
print(f"{'(unclaimed)':24s} {int(((D>0)&~claimed).sum()):6d}")
print('total', int((D > 0).sum()), 'max', int(D.max()))
print('hist: delta1', int(((D == 1).sum())), 'd2-4', int((((D >= 2) & (D <= 4)).sum())), 'd5-16', int((((D >= 5) & (D <= 16)).sum())), 'd17-64', int((((D >= 17) & (D <= 64)).sum())), 'd>64', int(((D > 64).sum())))
