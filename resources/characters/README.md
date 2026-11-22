# 衣橱装扮图片

装扮目录在 `packages/core/character-catalog.ts`。每套装扮有封面图、舞台站姿和一张小物图，放在 `outfits/collection-v*/` 下（文件名见目录）。

- `cover-layout.json`：封面里人物的实际范围，衣橱缩略图按它对齐。
- `wardrobe-layout.json`：由 `scripts/wardrobe-layout.py` 读取图片的透明通道生成，记录舞台站姿的范围和小物的裁切。
- `original-4k-20261109-art.json`、`user-art-20261008.json`：这些图片的哈希清单（用于缓存刷新和校验）。

**图片不在开源仓库里**（图零零的形象不开源）。没有图片时，衣橱里的内置装扮显示一个中性的占位人形，装扮本身照常可用：可以给它添加自己的视频、设为桌面。也可以在衣橱里点「添加」，用自己的图片新建装扮。有授权素材包时，把 PNG 按原文件名放进对应的 `outfits/collection-v*/` 文件夹，重新构建即可。
