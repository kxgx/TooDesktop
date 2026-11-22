# Studio typography

`TooDesktopSans.woff2` is an OFL-licensed subset of Noto Sans SC Variable, the font used by the approved Studio v6 preview. It is bundled and loaded locally, so another PC does not depend on the development machine's installed fonts or a web font service.

- Upstream: https://github.com/google/fonts/tree/main/ofl/notosanssc
- Source filename: `NotoSansSC[wght].ttf` (the development machine's `NotoSansSC-VF.ttf`).
- Original copyright: Adobe 2014–2021; Reserved Font Name: Source. Original metadata is retained; the CSS alias is TooDesktop Sans.
- License: [OFL.txt](OFL.txt); portable distributions also include `resources/licenses/Noto-Sans-SC-OFL.txt`.
- Coverage: Latin, common punctuation, CJK symbols/kana, CJK Extension A and basic ideographs, fullwidth forms. All variable weights are retained. Other scripts/rare extension characters use the system fallback.
- SHA-256: `ed68e44188bc4661f44a3d76f12459f95a8f6f76c3e750ffebf90b5b74ed0c83`.

Rebuild with Python, `fonttools==4.60.1` and `brotli==1.1.0`: `python scripts/build-ui-font.py <official-ttf>`. These tools are only needed when rebuilding the font asset; normal builds use the committed WOFF2.
