# Small speech models shipped with TooDesktop

Voice chat always needs speech detection and (when 叫她名字才开始听 is on) the wake word, also in 在线 mode.
They are tiny, so the app ships them; a user's own copy in `data\models` still wins. Weights are not in Git:
put these files here on the build machine (the release preflight checks them).

| Folder | Files | Size | Source / license |
|---|---|---|---|
| `vad/` | `silero_vad.onnx` | 0.6 MB | Silero VAD (sherpa-onnx `asr-models` release), MIT |
| `embed/` | `bge-small-zh-v1.5-f16.gguf` | about 48 MB | BAAI bge-small-zh-v1.5 (ModelScope `BAAI/bge-small-zh-v1.5`, license: MIT per its model card), converted to GGUF f16 with llama.cpp's `convert_hf_to_gguf.py`; the memory's recall by meaning. 48,326,208 bytes, SHA-256 `832749677ff57d1e0b742df45a590d83d32ac05ac3edf9215f705f0495e4afdd`. |
| `wake/` | `encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx`, `decoder-epoch-12-avg-2-chunk-16-left-64.onnx`, `joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx`, `tokens.txt` | 5.4 MB | sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01 (`kws-models` release), Apache-2.0 |

Copy them out of the full model folders (the app's one-click model download puts them under `data\models`):

```powershell
$from = 'data\models'; $to = 'resources\voice\bundled-models'
New-Item -ItemType Directory -Force "$to\vad", "$to\wake", "$to\embed" | Out-Null
Copy-Item "$from\vad\silero_vad.onnx" "$to\vad\"
$kws = "$from\wake\sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01"
'encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx','decoder-epoch-12-avg-2-chunk-16-left-64.onnx','joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx','tokens.txt' | % { Copy-Item "$kws\$_" "$to\wake\" }
```

The embedding model is ModelScope `BAAI/bge-small-zh-v1.5` converted with llama.cpp's `convert_hf_to_gguf.py`. That
converter does not know this WordPiece tokenizer's pre-tokenizer hash, so run it with `get_vocab_base_pre` returning
`default` (llama.cpp runs BERT models with its own WPM tokenizer, which does not use that field). Its vectors match
the original model in transformers exactly (CLS pooling, normalized).
