import json
import os
import statistics
from pathlib import Path

root = Path(__file__).resolve().parent.parent
evidence = root / "evidence"
rows = []
for rel, label in [
    (root / "../../resources/builtin-events/catalog.json", "builtin-events"),
    (root / "../../resources/rps-game/catalog.json", "rps-game"),
]:
    data = json.loads(rel.read_text(encoding="utf-8"))
    media = data.get("media", [])
    exts = {}
    dims = {}
    for item in media:
        ext = os.path.splitext(item.get("file", ""))[1].lower()
        exts[ext] = exts.get(ext, 0) + 1
        key = f'{item.get("width")}x{item.get("height")}'
        dims[key] = dims.get(key, 0) + 1
    sizes = [item.get("bytes", 0) for item in media]
    durations = [item.get("durationMs", 0) for item in media]
    rows.append({
        "catalog": label,
        "entries": len(media),
        "extensions": exts,
        "dimensions": dims,
        "bytes_min": min(sizes),
        "bytes_max": max(sizes),
        "bytes_total": sum(sizes),
        "duration_ms_min": min(durations),
        "duration_ms_max": max(durations),
    })
(evidence / "catalog-media-summary.json").write_text(
    json.dumps(rows, ensure_ascii=False, indent=2), encoding="utf-8"
)
print(json.dumps(rows, ensure_ascii=True, indent=2))
