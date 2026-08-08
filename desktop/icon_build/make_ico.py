#!/usr/bin/env python3
"""Build desktop/icon_build/AppIcon.ico from AppIcon-1024.png (Windows shortcut icon)."""
from __future__ import annotations

from pathlib import Path

_HERE = Path(__file__).resolve().parent


def main() -> int:
    try:
        from PIL import Image
    except ImportError:
        print("Pillow not installed — skip ico")
        return 0
    src = _HERE / "AppIcon-1024.png"
    out = _HERE / "AppIcon.ico"
    if not src.is_file():
        print(f"missing {src} — skip ico")
        return 0
    img = Image.open(src).convert("RGBA")
    sizes = [(16, 16), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)]
    img.save(out, sizes=sizes)
    print(f"wrote {out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
