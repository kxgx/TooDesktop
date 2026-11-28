import json
import subprocess
from pathlib import Path

files = [
    r"C:\Users\26959\视频\Blender视频输出\0030-0707.mp4",
    r"C:\Users\26959\视频\Captures\绝区零 2025-11-29 10-02-06.mp4",
    r"C:\Users\26959\视频\Captures\卡拉彼丘   2024-12-03 17-29-38.mp4",
    r"C:\Users\26959\视频\202310112219.mp4",
    r"C:\Users\26959\视频\原神 2026-01-16 22-53-44.mp4",
    r"C:\Users\26959\下载\xgx5624_V2.2.43.4_20251217_0815.mp4",
    r"C:\Users\26959\视频\下载和功能演示.mp4",
    r"C:\Users\26959\视频\南宫羽_病名为爱.mp4",
    r"C:\Users\26959\视频\2023-10-11 22-03-11.mkv",
    r"C:\Users\26959\视频\2026-11-05 22-19-31.mkv",
    r"C:\Users\26959\视频\2026-11-25 20-31-36.mkv",
    r"C:\Users\26959\下载\video_2025-04-17 07-29-32.avi",
]

rows = []
for path in files:
    p = Path(path)
    if not p.exists():
        rows.append({"file": path, "error": "missing"})
        continue
    cmd = [
        "ffprobe", "-v", "error", "-select_streams", "v:0",
        "-show_entries",
        "stream=codec_name,profile,width,height,pix_fmt,avg_frame_rate,bit_rate,color_transfer,color_primaries:format=duration,size",
        "-of", "json", str(p),
    ]
    try:
        out = subprocess.run(cmd, capture_output=True, check=True, timeout=120).stdout
        data = json.loads(out.decode("utf-8", "replace"))
        s = data["streams"][0]
        fmt = data.get("format", {})
        rows.append({
            "file": p.name,
            "path": str(p),
            "codec": s.get("codec_name"),
            "profile": s.get("profile"),
            "width": s.get("width"),
            "height": s.get("height"),
            "pix_fmt": s.get("pix_fmt"),
            "fps": s.get("avg_frame_rate"),
            "duration_s": round(float(fmt.get("duration", 0)), 1),
            "mb": round(float(fmt.get("size", p.stat().st_size)) / 1048576, 1),
            "color_transfer": s.get("color_transfer"),
            "hdr": s.get("color_transfer") in ("smpte2084", "arib-std-b67"),
        })
    except Exception as exc:
        rows.append({"file": p.name, "path": str(p), "error": str(exc)})

out = Path(__file__).resolve().parent.parent / "evidence" / "real-video-inventory.json"
out.write_text(json.dumps(rows, ensure_ascii=False, indent=2), encoding="utf-8")
print(f"wrote {out} ({len(rows)} rows)")
