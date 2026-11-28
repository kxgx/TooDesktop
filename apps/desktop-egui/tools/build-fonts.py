"""构建资源生成：把变量字体实例化为 egui 可直接加载的静态字重。

- TooDesktopSans.woff2（wght 100-900 变量）→ 400/500/600/650 四个 woff2 实例
  （egui/ab_glyph 不支持变量字重，Chromium 侧 CSS font-weight 会插值出这些字重）
- SegUIVar.ttf（Segoe UI Variable，wght/opsz 变量）→ wordmark 用的
  "Segoe UI Variable Display" 600。
- segoeuib.ttf（静态 Segoe UI Bold）ASCII 子集 → 「配置向导」顶栏字标用的
  `segui-bold-wordmark-700.ttf`（`.setup-head .wordmark` 继承静态 "Segoe UI"，
  Chromium 实测平台字体 postScriptName=SegoeUI-Bold；与上面的 Variable Display 600
  不是同一字体，不能复用）。

  **opsz=36（Display 族的默认光学尺寸），不是字号 13**：实测参考图（Chromium 152
  实拍）的 wordmark 与 opsz=36 实例逐像素差 337（max 79），与 opsz=13 差 572（max 162）——
  Chromium 对系统安装的 Segoe UI Variable **不应用** `font-optical-sizing:auto`
  （只有 @font-face 加载的可变字体才走 auto），因此用 Display 族默认 opsz。
  改动此值会让「设置 → 模型」屏 wordmark 失配（`--skia-screen` 可复验）。

输出到 apps/desktop-egui/assets/fonts/（构建产物，可由本脚本重新生成）。
"""
import sys
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

REPO = Path(r"C:\Users\26959\文档\部署测试\TooDesktop-Rust")
SRC_SANS = REPO / "apps/desktop/renderer/src/fonts/TooDesktopSans.woff2"
SRC_SEGOE = Path(r"C:\Windows\Fonts\SegUIVar.ttf")
OUT = REPO / "apps/desktop-egui/assets/fonts"
OUT.mkdir(parents=True, exist_ok=True)


def instance(src: Path, axes: dict, out: Path, flavor: str) -> None:
    font = TTFont(str(src))
    instancer.instantiateVariableFont(font, axes, inplace=True, updateFontNames=False)
    font.flavor = flavor
    font.save(str(out))
    print(f"{out.name}: {out.stat().st_size} bytes  axes={axes}")


def metrics(path: Path) -> None:
    font = TTFont(str(path))
    upem = font["head"].unitsPerEm
    hhea = font["hhea"]
    os2 = font["OS/2"]
    print(f"== {path.name} == upem={upem}")
    print(f"  hhea  asc={hhea.ascent} desc={hhea.descent} gap={hhea.lineGap}")
    print(f"  typo  asc={os2.sTypoAscender} desc={os2.sTypoDescender} gap={os2.sTypoLineGap}")
    print(f"  win   asc={os2.usWinAscent} desc={os2.usWinDescent}")
    if "fvar" in font:
        for a in font["fvar"].axes:
            print(f"  axis {a.axisTag}: default={a.defaultValue} min={a.minValue} max={a.maxValue}")


if __name__ == "__main__":
    metrics(SRC_SANS)
    if SRC_SEGOE.exists():
        metrics(SRC_SEGOE)
    if "--write" in sys.argv:
        for w in (400, 500, 600, 650):
            instance(SRC_SANS, {"wght": w}, OUT / f"TooDesktopSans-{w}.woff2", "woff2")
        if SRC_SEGOE.exists():
            # SegUIVar 全量实例化会触发 fontTools 合并缺陷（varidx KeyError）；
            # 先子集化到 ASCII（wordmark 只有 "TooDesktop"）再实例化即可稳定生成。
            seg = TTFont(str(SRC_SEGOE))
            opts = subset.Options()
            opts.name_IDs = ["*"]
            opts.layout_features = ["*"]
            opts.notdef_outline = True
            sub = subset.Subsetter(options=opts)
            sub.populate(unicodes=list(range(0x20, 0x7F)))
            sub.subset(seg)
            instancer.instantiateVariableFont(
                seg, {"wght": 600, "opsz": 36}, inplace=True, updateFontNames=False
            )
            seg.flavor = None
            out = OUT / "segui-var-wordmark-600.ttf"
            seg.save(str(out))
            print(f"{out.name}: {out.stat().st_size} bytes  axes={{wght:600, opsz:36}}")
        # 「配置向导」顶栏字标：`.setup-head .wordmark` 的 font-family 是静态 "Segoe UI"、
        # weight 650，Chromium 实际选 **SegoeUI-Bold**（CDP getPlatformFontsForNode 实测）。
        # 与上面的 Variable Display 600 不是同一字体，不能复用。
        src_bold = Path(r"C:\Windows\Fonts\segoeuib.ttf")
        if src_bold.exists():
            bold = TTFont(str(src_bold))
            opts = subset.Options()
            opts.name_IDs = ["*"]
            opts.layout_features = ["*"]
            opts.notdef_outline = True
            opts.hinting = True
            opts.legacy_kern = True
            sub = subset.Subsetter(options=opts)
            sub.populate(unicodes=list(range(0x20, 0x7F)))
            sub.subset(bold)
            bold.flavor = None
            out = OUT / "segui-bold-wordmark-700.ttf"
            bold.save(str(out))
            print(f"{out.name}: {out.stat().st_size} bytes  static SegoeUI-Bold ASCII 子集")
