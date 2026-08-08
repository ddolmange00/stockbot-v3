#!/usr/bin/env python3
"""STOCK DESK 앱 아이콘 — 심플·세련 차트 마크.

컨셉: 다크 글래스 스쿼클 위에 하나의 상승 궤적 + 피벗 캔들 하나 + STOCK 워드마크.
과한 그리드·다중 캔들·블룸은 쓰지 않는다.

Pillow → 1024 마스터 → iconset. .icns 는 build 스크립트가 iconutil 로 조립.
실행: .venv/bin/python desktop/icon_build/make_icon.py
"""
from __future__ import annotations

import math
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont

_HERE = Path(__file__).resolve().parent

# 팔레트 — 데스크 다크 + 국장 상승 악센트
_BG0 = (20, 24, 32)
_BG1 = (12, 14, 20)
_GOLD = (220, 178, 72)
_GOLD_SOFT = (236, 210, 140)
_GOLD_DIM = (168, 132, 52)
_LINE = (198, 160, 72)
_INK = (248, 244, 232)       # 거의 화이트 크림 (워드마크)
_RIM = (58, 66, 82)
_SPEC = (255, 255, 255)

_FONT_PATH = Path("/System/Library/Fonts/HelveticaNeue.ttc")
_FONT_BOLD = 1       # Bold
_FONT_COND = 4       # Condensed Bold
_WORD = "STOCK"


def _lerp(a: tuple[int, ...], b: tuple[int, ...], t: float) -> tuple[int, ...]:
    t = max(0.0, min(1.0, t))
    return tuple(int(a[i] + (b[i] - a[i]) * t) for i in range(len(a)))


def _rounded_mask(size: int, radius_frac: float = 0.223) -> Image.Image:
    mask = Image.new("L", (size, size), 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        [0, 0, size - 1, size - 1], radius=int(size * radius_frac), fill=255,
    )
    return mask


def _bg(size: int) -> Image.Image:
    """조용한 2-stop 그라데이션 + 아주 옅은 비네트."""
    img = Image.new("RGB", (size, size))
    px = img.load()
    assert px is not None
    cx = cy = size * 0.5
    max_d = size * 0.72
    for y in range(size):
        vt = y / max(size - 1, 1)
        base = _lerp(_BG0, _BG1, vt ** 0.9)
        for x in range(size):
            d = math.hypot(x - cx, y - cy) / max_d
            shade = min(1.0, d ** 1.4) * 0.22
            px[x, y] = _lerp(base, (0, 0, 0), shade)  # type: ignore[assignment]
    return img


def _load_font(px: int, *, condensed: bool = True) -> ImageFont.ImageFont:
    if _FONT_PATH.is_file():
        idx = _FONT_COND if condensed else _FONT_BOLD
        try:
            return ImageFont.truetype(str(_FONT_PATH), px, index=idx)
        except OSError:
            try:
                return ImageFont.truetype(str(_FONT_PATH), px, index=_FONT_BOLD)
            except OSError:
                pass
    arial = Path("/System/Library/Fonts/Supplemental/Arial Bold.ttf")
    if arial.is_file():
        return ImageFont.truetype(str(arial), px)
    return ImageFont.load_default()


def _smooth_polyline(pts: list[tuple[float, float]], steps: int = 48) -> list[tuple[int, int]]:
    """Catmull-Rom 유사 샘플링 — 각진 꺾임 없이 부드러운 궤적."""
    if len(pts) < 2:
        return [(int(p[0]), int(p[1])) for p in pts]
    # 끝점 패딩
    ext = [pts[0], *pts, pts[-1]]
    out: list[tuple[int, int]] = []
    segs = len(pts) - 1
    for i in range(segs):
        p0, p1, p2, p3 = ext[i], ext[i + 1], ext[i + 2], ext[i + 3]
        n = steps if i < segs - 1 else steps + 1
        for s in range(n):
            t = s / steps
            t2, t3 = t * t, t * t * t
            x = 0.5 * (
                (2 * p1[0])
                + (-p0[0] + p2[0]) * t
                + (2 * p0[0] - 5 * p1[0] + 4 * p2[0] - p3[0]) * t2
                + (-p0[0] + 3 * p1[0] - 3 * p2[0] + p3[0]) * t3
            )
            y = 0.5 * (
                (2 * p1[1])
                + (-p0[1] + p2[1]) * t
                + (2 * p0[1] - 5 * p1[1] + 4 * p2[1] - p3[1]) * t2
                + (-p0[1] + 3 * p1[1] - 3 * p2[1] + p3[1]) * t3
            )
            out.append((int(round(x)), int(round(y))))
    return out


def _draw_path(
    size: int,
    points: list[tuple[int, int]],
    *,
    width: int,
    color: tuple[int, int, int],
    alpha: int,
) -> Image.Image:
    layer = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    if len(points) < 2:
        return layer
    d = ImageDraw.Draw(layer)
    d.line(points, fill=(*color, alpha), width=width, joint="curve")
    # 라인 끝을 둥글게
    r = max(1, width // 2)
    for x, y in (points[0], points[-1]):
        d.ellipse([x - r, y - r, x + r, y + r], fill=(*color, alpha))
    return layer


def _pivot_candle(size: int, cx: int, cy: int) -> Image.Image:
    """피벗 한 개 — 골드 바디 + 짧은 심지. 아이콘의 유일한 캔들."""
    layer = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)

    half_w = max(6, int(size * 0.055))
    body_h = max(14, int(size * 0.145))
    wick_w = max(2, half_w // 5)
    wick_up = max(8, int(size * 0.055))
    wick_dn = max(6, int(size * 0.04))

    top = cy - body_h // 2
    bot = cy + body_h // 2

    # 아주 옅은 후광 (한 겹만)
    glow_r = int(half_w * 2.8)
    glow = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    gd = ImageDraw.Draw(glow)
    gd.ellipse(
        [cx - glow_r, cy - glow_r, cx + glow_r, cy + glow_r],
        fill=(*_GOLD, 55),
    )
    glow = glow.filter(ImageFilter.GaussianBlur(radius=max(4, size // 50)))
    layer.alpha_composite(glow)

    # 심지
    d.rounded_rectangle(
        [cx - wick_w // 2, top - wick_up, cx + wick_w // 2, bot + wick_dn],
        radius=wick_w // 2,
        fill=(*_GOLD_DIM, 255),
    )

    # 바디 (상단 밝 → 하단 살짝 어둡)
    body_w = half_w * 2 + 1
    body_h_px = bot - top
    body = Image.new("RGBA", (body_w, body_h_px), (0, 0, 0, 0))
    bp = body.load()
    assert bp is not None
    for y in range(body_h_px):
        t = y / max(body_h_px - 1, 1)
        row = _lerp(_GOLD_SOFT, _GOLD_DIM, t * 0.75)
        for x in range(body_w):
            sx = x / max(body_w - 1, 1)
            # 좌측 얇은 스펙
            if sx < 0.30:
                row2 = _lerp(row, (255, 255, 255), (1.0 - sx / 0.30) * 0.28)
            else:
                row2 = row
            bp[x, y] = (*row2, 255)  # type: ignore[assignment]
    m = Image.new("L", (body_w, body_h_px), 0)
    ImageDraw.Draw(m).rounded_rectangle(
        [0, 0, body_w - 1, body_h_px - 1],
        radius=max(3, half_w // 2),
        fill=255,
    )
    layer.paste(body, (cx - half_w, top), m)
    return layer


def _wordmark(size: int) -> Image.Image:
    """하단 중앙 STOCK — 넓은 자간, 얇은 크림 톤."""
    layer = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    # Dock/작은 사이즈 가독성 — 워드마크 크게 (코너 잘림 직전 한도)
    font_px = max(28, int(size * 0.155))
    font = _load_font(font_px, condensed=True)
    tracking = max(1, int(size * 0.010))

    d = ImageDraw.Draw(layer)
    widths: list[int] = []
    heights: list[int] = []
    for ch in _WORD:
        b = d.textbbox((0, 0), ch, font=font)
        widths.append(b[2] - b[0])
        heights.append(b[3] - b[1])
    total_w = sum(widths) + tracking * (len(_WORD) - 1)
    max_h = max(heights)

    x = (size - total_w) // 2
    # 하단 스쿼클 여백 안에 맞춤
    y = int(size * 0.82) - max_h // 2

    # 아주 옅은 디바이더
    mid = size // 2
    div_y = y - max(5, size // 80)
    half = int(total_w * 0.26)
    d.line(
        [(mid - half, div_y), (mid + half, div_y)],
        fill=(*_GOLD, 60),
        width=max(1, size // 450),
    )

    cx = x
    for ch, w in zip(_WORD, widths, strict=True):
        d.text((cx, y), ch, font=font, fill=(*_INK, 245))
        cx += w + tracking
    return layer


def render_master(size: int = 1024) -> Image.Image:
    mask = _rounded_mask(size)
    canvas = Image.new("RGBA", (size, size), (0, 0, 0, 0))

    # 1) 배경
    bg = _bg(size).convert("RGBA")
    canvas.paste(bg, (0, 0), mask)

    # 2) 상승 궤적 + 피벗 캔들
    #    라인 = 과거 시리즈, 캔들 = 현재 봉. 살짝 띄워 로고처럼 읽히게.
    pivot_cx = int(size * 0.71)
    pivot_cy = int(size * 0.29)
    anchors = [
        (size * 0.16, size * 0.64),
        (size * 0.30, size * 0.58),
        (size * 0.42, size * 0.52),
        (size * 0.52, size * 0.46),
        (size * 0.58, size * 0.40),
    ]
    path = _smooth_polyline(anchors, steps=40)

    glow = _draw_path(
        size, path,
        width=max(6, size // 55),
        color=_GOLD,
        alpha=48,
    ).filter(ImageFilter.GaussianBlur(radius=max(3, size // 80)))
    core = _draw_path(
        size, path,
        width=max(3, size // 110),
        color=_LINE,
        alpha=230,
    )

    mark = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    mark.alpha_composite(glow)
    mark.alpha_composite(core)
    mark.alpha_composite(_pivot_candle(size, pivot_cx, pivot_cy))

    d = ImageDraw.Draw(mark)
    # 시리즈 시작 틱
    sx, sy = path[0]
    tick = max(2, size // 180)
    d.ellipse(
        [sx - tick, sy - tick, sx + tick, sy + tick],
        fill=(*_GOLD_DIM, 200),
    )
    # 시리즈 끝 틱 — 현재 봉으로 이어지는 암시
    ex, ey = path[-1]
    end_r = max(3, size // 140)
    d.ellipse(
        [ex - end_r, ey - end_r, ex + end_r, ey + end_r],
        fill=(*_GOLD_SOFT, 240),
    )

    m_clip = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    m_clip.paste(mark, (0, 0), mask)
    canvas.alpha_composite(m_clip)

    # 3) 워드마크
    word = _wordmark(size)
    w_clip = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    w_clip.paste(word, (0, 0), mask)
    canvas.alpha_composite(w_clip)

    # 4) 상단 스펙큘러 (얇게)
    spec = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    sd = ImageDraw.Draw(spec)
    band = int(size * 0.30)
    for y in range(band):
        t = y / max(band - 1, 1)
        a = int(28 * (1.0 - t) ** 2.0)
        sd.line([(0, y), (size, y)], fill=(*_SPEC, a))
    s_clip = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    s_clip.paste(spec, (0, 0), mask)
    canvas.alpha_composite(s_clip)

    # 5) 림
    final = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    final.paste(canvas, (0, 0), mask)
    rd = ImageDraw.Draw(final)
    r = int(size * 0.223)
    inset = max(2, size // 100)
    rd.rounded_rectangle(
        [inset, inset, size - 1 - inset, size - 1 - inset],
        radius=max(1, r - inset),
        outline=(*_RIM, 140),
        width=max(1, size // 320),
    )
    rd.rounded_rectangle(
        [0, 0, size - 1, size - 1],
        radius=r,
        outline=(*_SPEC, 22),
        width=max(1, size // 450),
    )
    return final


def main() -> int:
    master = render_master(1024)
    master_path = _HERE / "AppIcon-1024.png"
    master.save(master_path, optimize=True)

    iconset = _HERE / "AppIcon.iconset"
    iconset.mkdir(exist_ok=True)
    specs = [
        (16, "16x16"), (32, "16x16@2x"), (32, "32x32"), (64, "32x32@2x"),
        (128, "128x128"), (256, "128x128@2x"), (256, "256x256"), (512, "256x256@2x"),
        (512, "512x512"), (1024, "512x512@2x"),
    ]
    for px, name in specs:
        master.resize((px, px), Image.LANCZOS).save(iconset / f"icon_{name}.png")
    print(f"icon master: {master_path}\niconset: {iconset} ({len(specs)} sizes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
